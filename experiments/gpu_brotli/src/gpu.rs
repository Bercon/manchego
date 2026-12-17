//! The host side: wgpu, the batch's buffers, dispatches in chunks that fit the binding limits.

use crate::enc::{HSIZE, K, Params};
use std::time::Instant;

pub const SHADER: &str = include_str!("shader.wgsl");
const WG: u32 = 64;
/// The most arena memory a batch uses at once.
const ARENA_BUDGET: u64 = 20 << 30;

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
    /// stage B: chain, match search per position, parse, emit
    pub stages: [wgpu::ComputePipeline; 6],
    /// parse_mp for lanes per page 1, 2, 4, 8, 16, 32
    pub mp: Vec<(u32, wgpu::ComputePipeline)>,
    pub limits: wgpu::Limits,
    pub name: String,
    /// the large buffers, kept between calls (wgpu zeroes a new buffer: 2 GB of arena per call)
    cache: std::cell::RefCell<Vec<Option<(u64, wgpu::Buffer)>>>,
}

/// A batch's results and times.
pub struct Batch {
    /// per page: the size in bits and (when written) the stream
    pub bits: Vec<u32>,
    pub streams: Vec<Vec<u8>>,
    /// the whole call: upload, dispatches, read back
    pub seconds: f64,
    pub chunks: usize,
    /// split mode, timed: seconds in chain, match, parse, emit (summed over the chunks)
    pub stage_seconds: [f64; 4],
    /// packing and uploading the pages, until the first dispatch is recorded
    pub upload_seconds: f64,
    /// from the submit to the results read back
    pub wait_seconds: f64,
}

/// How a batch is dispatched.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// one kernel, one page per invocation
    Fused,
    /// four kernels, the match search one invocation per position
    Split,
    /// Split, waiting after each stage to time it
    SplitTimed,
    /// Split with the parse one workgroup (32 lanes) per page
    Wg,
    /// Wg, timed
    WgTimed,
    /// Split with the parse one workgroup per page, its nodes in workgroup memory
    Sh,
    /// Sh, timed
    ShTimed,
    /// Split with the parse several pages per workgroup, this many lanes each
    Mp(u32),
    /// Mp, timed
    MpTimed(u32),
}

impl Gpu {
    fn buffer(&self, slot: usize, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
        let mut c = self.cache.borrow_mut();
        if c.len() <= slot {
            c.resize(slot + 1, None);
        }
        if let Some((sz, b)) = &c[slot] {
            if *sz >= size {
                return b.clone();
            }
        }
        c[slot] = None;
        let b = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        c[slot] = Some((size, b.clone()));
        b
    }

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
        let storage = |b: u32, ro: bool| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: ro },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                storage(1, true),
                storage(2, true),
                storage(3, false),
                storage(4, false),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let mkc = |e: &str, constants: &[(&str, f64)]| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(e),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(e),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                cache: None,
            })
        };
        let mk = |e: &str| mkc(e, &[]);
        let mp = [1u32, 2, 4, 8, 16, 32].iter().map(|&lp| (lp, mkc("parse_mp", &[("LP", lp as f64)]))).collect();
        let pipeline = mk("encode_page");
        let stages = [mk("chain_page"), mk("match_pos"), mk("parse_page"), mk("emit_page"), mk("parse_wg"), mk("parse_sh")];
        Ok(Gpu { device, queue, pipeline, stages, mp, limits, cache: Default::default(), name: format!("{} ({:?})", info.name, info.backend) })
    }

    /// Encodes a batch. `write`: the streams too, else only their sizes.
    pub fn encode(&self, pages: &[Vec<u8>], p: Params, write: bool) -> Batch {
        self.encode_with(pages, p, write, Mode::Fused)
    }

    pub fn encode_with(&self, pages: &[Vec<u8>], p: Params, write: bool, mode: Mode) -> Batch {
        let t = Instant::now();
        let maxn = pages.iter().map(|x| x.len()).max().unwrap_or(1) as u32;
        let aw = arena_words(maxn);
        let ow = out_words(maxn, write);
        // a binding's byte offsets must fit in u32 words of the shader's indices too
        let max_bind = (self.limits.max_storage_buffer_binding_size as u64).min(self.limits.max_buffer_size).min(1 << 31);
        let per_chunk = ((max_bind / (aw as u64 * 4)) as usize).min((max_bind / (ow as u64 * 4)) as usize).min(pages.len()).max(1);
        // longest first, so that a workgroup's pages are of similar lengths (it runs to the
        // longest) and the long ones start first; the results are put back in order below
        let mut order: Vec<usize> = (0..pages.len()).collect();
        order.sort_by_key(|&k| std::cmp::Reverse(pages[k].len()));
        let pages: Vec<&Vec<u8>> = order.iter().map(|&k| &pages[k]).collect();
        let pages = &pages[..];
        // pages packed into words, each from a word boundary
        let mut data: Vec<u8> = Vec::with_capacity(pages.iter().map(|x| x.len() + 3).sum::<usize>() + 4);
        let mut info: Vec<u32> = Vec::with_capacity(2 * pages.len());
        for pg in pages {
            info.push((data.len() / 4) as u32);
            info.push(pg.len() as u32);
            data.extend_from_slice(pg);
            data.resize(data.len().div_ceil(4) * 4, 0);
        }
        data.extend_from_slice(&[0; 4]);
        let dev = &self.device;
        let data_b = self.buffer(1000, "data", data.len() as u64, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let info_b = self.buffer(1001, "info", info.len() as u64 * 4, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        self.queue.write_buffer(&data_b, 0, &data);
        self.queue.write_buffer(&info_b, 0, bytemuck::cast_slice(&info));
        let read_b = self.buffer(0, "readback", pages.len() as u64 * ow as u64 * 4, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        // chunks of equal size, each with its own arena, out and params buffers, so that their
        // dispatches can run at once; at most ARENA_BUDGET bytes of arenas, slots reused beyond
        let nch = pages.len().div_ceil(per_chunk);
        let per = pages.len().div_ceil(nch);
        let slots = ((ARENA_BUDGET / (per as u64 * aw as u64 * 4)) as usize).clamp(1, nch);
        let mut groups_of = Vec::new();
        for k in 0..nch {
            let first = k * per;
            let n = per.min(pages.len() - first);
            let sl = k % slots;
            let uni_b = self.buffer(1 + 3 * sl, "params", 32, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
            let arena_b = self.buffer(2 + 3 * sl, "arena", per as u64 * aw as u64 * 4, wgpu::BufferUsages::STORAGE);
            let out_b = self.buffer(3 + 3 * sl, "out", per as u64 * ow as u64 * 4, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
            let u = Uniform { npages: n as u32, flags: p.flags(), maxn, arena_words: aw, out_words: ow, write: write as u32, first: first as u32, _p: 0 };
            self.queue.write_buffer(&uni_b, 0, bytemuck::bytes_of(&u));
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
            groups_of.push((first, n, bg, out_b));
        }
        let mut stage_seconds = [0.0; 4];
        let upload_seconds = t.elapsed().as_secs_f64();
        let tw = Instant::now();
        let wg = matches!(mode, Mode::Wg | Mode::WgTimed | Mode::Sh | Mode::ShTimed);
        let sh = matches!(mode, Mode::Sh | Mode::ShTimed);
        let timed = matches!(mode, Mode::SplitTimed | Mode::WgTimed | Mode::ShTimed | Mode::MpTimed(_));
        let lp = match mode { Mode::Mp(l) | Mode::MpTimed(l) => l, _ => 0 };
        let stages: Vec<(&wgpu::ComputePipeline, usize)> = if mode == Mode::Fused {
            vec![(&self.pipeline, 9)]
        } else {
            (0..4).map(|k| (if k == 2 && lp > 0 { &self.mp.iter().find(|x| x.0 == lp).expect("lanes per page: 1, 2, 4, 8, 16 or 32").1 } else if k == 2 && sh { &self.stages[5] } else if k == 2 && wg { &self.stages[4] } else { &self.stages[k] }, k)).collect()
        };
        let mut enc = dev.create_command_encoder(&Default::default());
        for &(st, k) in &stages {
            let ts = Instant::now();
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(st);
                for (_, n, bg, _) in &groups_of {
                    let n = *n as u32;
                    pass.set_bind_group(0, bg, &[]);
                    let (y, z) = if n > 65535 { (65535, n.div_ceil(65535)) } else { (n, 1) };
                    if k == 1 {
                        pass.dispatch_workgroups(maxn.div_ceil(WG), y, z);
                    } else if k == 2 && lp > 0 {
                        let g = n.div_ceil(32 / lp);
                        let (x, y) = if g > 65535 { (65535, g.div_ceil(65535)) } else { (g, 1) };
                        pass.dispatch_workgroups(x, y, 1);
                    } else if k == 2 && wg {
                        pass.dispatch_workgroups(y, z, 1);
                    } else {
                        pass.dispatch_workgroups(n.div_ceil(WG), 1, 1);
                    }
                }
            }
            if timed {
                self.queue.submit([enc.finish()]);
                dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                stage_seconds[k] += ts.elapsed().as_secs_f64();
                enc = dev.create_command_encoder(&Default::default());
            }
        }
        for (first, n, _, out_b) in &groups_of {
            enc.copy_buffer_to_buffer(out_b, 0, &read_b, *first as u64 * ow as u64 * 4, *n as u64 * ow as u64 * 4);
        }
        self.queue.submit([enc.finish()]);
        let chunks = nch;
        let slice = read_b.slice(..pages.len() as u64 * ow as u64 * 4);
        slice.map_async(wgpu::MapMode::Read, |r| r.unwrap());
        dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let words: Vec<u32> = bytemuck::cast_slice(&slice.get_mapped_range().unwrap()).to_vec();
        let wait_seconds = tw.elapsed().as_secs_f64();
        read_b.unmap();
        let mut bits = vec![0; pages.len()];
        let mut streams = vec![Vec::new(); if write { pages.len() } else { 0 }];
        for (k, &dst) in order.iter().enumerate() {
            let o = k * ow as usize;
            let b = words[o];
            bits[dst] = b;
            if write {
                let nb = b.div_ceil(8) as usize;
                let mut s: Vec<u8> = bytemuck::cast_slice(&words[o + 1..o + 1 + nb.div_ceil(4)]).to_vec();
                s.truncate(nb);
                streams[dst] = s;
            }
        }
        Batch { bits, streams, seconds: t.elapsed().as_secs_f64(), chunks, stage_seconds, upload_seconds, wait_seconds }
    }
}
