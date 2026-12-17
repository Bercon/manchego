//! The host side: wgpu, the batch's buffers, dispatches in chunks that fit the binding limits.

use crate::enc::{HSIZE, K, Params};
use std::time::Instant;
use wgpu::util::DeviceExt;

pub const SHADER: &str = include_str!("shader.wgsl");
const WG: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniform {
    npages: u32,
    flags: u32,
    maxn: u32,
    arena_words: u32,
    out_words: u32,
    write: u32,
    first: u32,
    _p: u32,
}

/// Words of the arena per page, as `layout()` in the shader.
pub fn arena_words(maxn: u32) -> u32 {
    let m = maxn;
    HSIZE as u32 + m + m * K as u32 + 5 * (m + 1) + 3 * (m + 1) + 4 * 1024 + 3 * 704 + 2 * 1408 + 720 + 4 * 18
}

/// Words of output per page: the size in bits, then the stream.
pub fn out_words(maxn: u32, write: bool) -> u32 {
    if write { 2 + (maxn * 16 + 32768) / 32 } else { 1 }
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub pipeline: wgpu::ComputePipeline,
    pub limits: wgpu::Limits,
    pub name: String,
}

/// A batch's results and times.
pub struct Batch {
    /// per page: the size in bits and (when written) the stream
    pub bits: Vec<u32>,
    pub streams: Vec<Vec<u8>>,
    /// the whole call: upload, dispatches, read back
    pub seconds: f64,
    pub chunks: usize,
}

impl Gpu {
    pub fn new() -> Result<Gpu, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        let limits = adapter.limits();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("gpu_brotli"),
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader.wgsl"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("encode_page"),
            layout: None,
            module: &module,
            entry_point: Some("encode_page"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Gpu { device, queue, pipeline, limits, name: format!("{} ({:?})", info.name, info.backend) })
    }

    /// Encodes a batch. `write`: the streams too, else only their sizes.
    pub fn encode(&self, pages: &[Vec<u8>], p: Params, write: bool) -> Batch {
        let t = Instant::now();
        let maxn = pages.iter().map(|x| x.len()).max().unwrap_or(1) as u32;
        let aw = arena_words(maxn);
        let ow = out_words(maxn, write);
        // a binding's byte offsets must fit in u32 words of the shader's indices too
        let max_bind = (self.limits.max_storage_buffer_binding_size as u64).min(self.limits.max_buffer_size).min(1 << 31);
        let per_chunk = ((max_bind / (aw as u64 * 4)) as usize).min((max_bind / (ow as u64 * 4)) as usize).min(pages.len()).max(1);
        // pages packed into words
        let mut data: Vec<u32> = Vec::new();
        let mut info: Vec<u32> = Vec::new();
        for pg in pages {
            info.push(data.len() as u32);
            info.push(pg.len() as u32);
            for c in pg.chunks(4) {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                data.push(u32::from_le_bytes(w));
            }
        }
        data.push(0);
        let dev = &self.device;
        let data_b = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("data"),
            contents: bytemuck::cast_slice(&data),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let info_b = dev.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("info"),
            contents: bytemuck::cast_slice(&info),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let uni_b = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("params"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let arena_b = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("arena"),
            size: per_chunk as u64 * aw as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let out_bytes = per_chunk as u64 * ow as u64 * 4;
        let out_b = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("out"),
            size: out_bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read_b = dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: pages.len() as u64 * ow as u64 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uni_b.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: data_b.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: info_b.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: arena_b.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: out_b.as_entire_binding() },
            ],
        });
        let mut chunks = 0;
        let mut first = 0;
        while first < pages.len() {
            let n = per_chunk.min(pages.len() - first);
            let u = Uniform {
                npages: n as u32,
                flags: p.flags(),
                maxn,
                arena_words: aw,
                out_words: ow,
                write: write as u32,
                first: first as u32,
                _p: 0,
            };
            self.queue.write_buffer(&uni_b, 0, bytemuck::bytes_of(&u));
            let mut enc = dev.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bg, &[]);
                pass.dispatch_workgroups((n as u32).div_ceil(WG), 1, 1);
            }
            enc.copy_buffer_to_buffer(&out_b, 0, &read_b, first as u64 * ow as u64 * 4, n as u64 * ow as u64 * 4);
            self.queue.submit([enc.finish()]);
            // one chunk at a time: the arena and out buffers are reused
            dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            first += n;
            chunks += 1;
        }
        let slice = read_b.slice(..);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let words: Vec<u32> = bytemuck::cast_slice(&slice.get_mapped_range().unwrap()).to_vec();
        read_b.unmap();
        let mut bits = Vec::with_capacity(pages.len());
        let mut streams = Vec::new();
        for k in 0..pages.len() {
            let o = k * ow as usize;
            let b = words[o];
            bits.push(b);
            if write {
                let nb = b.div_ceil(8) as usize;
                let mut s: Vec<u8> = bytemuck::cast_slice(&words[o + 1..o + 1 + nb.div_ceil(4)]).to_vec();
                s.truncate(nb);
                streams.push(s);
            }
        }
        Batch { bits, streams, seconds: t.elapsed().as_secs_f64(), chunks }
    }
}
