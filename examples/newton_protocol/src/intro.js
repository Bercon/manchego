// Newton Protocol (HBC-00017, Revision 2019): 50 balls in a box, simulated and path traced on the
// GPU in WebGL 2, with soundbox music. Four fragment shaders run every frame:
//   particles  the physics: positions and velocities of 58 spheres (the walls are spheres too) in
//              58x1 float textures, two framebuffers taking turns
//   scene      the path tracer: lighting, motion vectors and albedo into one of six framebuffers
//              (the last six frames are kept for the temporal anti-aliasing)
//   blur       run twice: horizontally, then vertically multiplied with the albedo
//   post       follows the motion vectors back through the five previous frames and averages
//              the matching pixels, then gamma
// The music is generated first (a few seconds) and starts on the first click.

/*
* The player and music is done using https://github.com/mbitsnbites/soundbox . Obviously it's been
* heavily minimizied and all non-essential functionality has been striped away, such as performance
* since this is only run in the beginning of the demo to generate the music. This doesn't run when
* audio is actually playing.
*
* Original license for the minified player, that was used as a base for the version seen here
*
* Copyright (c) 2011-2013 Marcus Geelnard
*
* This software is provided 'as-is', without any express or implied
* warranty. In no event will the authors be held liable for any damages
* arising from the use of this software.
*
* Permission is granted to anyone to use this software for any purpose,
* including commercial applications, and to alter it and redistribute it
* freely, subject to the following restrictions:
*
* 1. The origin of this software must not be misrepresented; you must not
*    claim that you wrote the original software. If you use this software
*    in a product, an acknowledgment in the product documentation would be
*    appreciated but is not required.
*
* 2. Altered source versions must be plainly marked as such, and must not be
*    misrepresented as being the original software.
*
* 3. This notice may not be removed or altered from any source
*    distribution.
*
*/

// The music player: soundbox (https://github.com/mbitsnbites/soundbox), heavily minimized, with
// the song in three instruments. It renders the whole song into a WAV file at the start.

var i;
var j;
var asf;
var rowLen = 5513;
var patternLen = 64;
var mNumWords = rowLen * patternLen * (18 + 1) * 2; // mLastRow == 18

// Reused
var mMixBuf = new Int32Array(mNumWords); // Create work buffer (initially cleared)
var wave = new Uint8Array(44 + mNumWords * 2);
//wave.set(
//  [82, 73, 70, 70,
//    i & 255, (i >> 8) & 255, (i >> 16) & 255, (i >> 24) & 255,
//    87, 65, 86, 69, 102, 109, 116, 32, 16, 0, 0, 0, 1, 0, 2, 0,
//    68, 172, 0, 0, 16, 177, 2, 0, 4, 0, 16, 0, 100, 97, 116, 97,
//    j & 255, (j >> 8) & 255, (j >> 16) & 255, (j >> 24) & 255]
//);
//console.log(JSON.stringify(agasgsdgsdg));

var columns = [
  [29, , , , 44, , , , 36, , , , , , , , 43, , , , , , , , 51],
  [27, , , , 44, , , , 36, , , , , , , , 43, , , , , , , , 51],
  [25, , , , 44, , , , 36, , , , , , , , 41, , , , , , , , 49],
  [24, , , , 44, , , , 41, , , , , , , , 55, , , , , , , , 47, , , , , , , , 23, , , , 43, , , , 35, , , , , , , , 38, , , , , , , , 41],
  [31, , , , 39, , , , 36, , , , , , , , 43, , , , , , , , 51],
  [27, , , , 43, , , , 34, , , , , , , , 43, , , , , , , , 51],
  [27, , , , 44, , , , 36, , , , , , , , 44, , , , , , , , 51],
  [27, , , , 42, , , , 35, , , , , , , , 42, , , , , , , , 51, , , , , , , , 25, , , , , , , , , , , , , , , , 34],
  [5, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 5],
  [3, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 3],
  [1, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 1],
  [8, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 11],
  [12, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 12],
  [8, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 10],
  [11, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 10],
  [36, 44],
  [36, 51],
  [47, , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , , 46],
];

var patterns = [
  //[1, 2, 3, 4, 5, 6, 7, 8, 1, 1, 2, 3, 4, 5, 6, 7, 8, 1],
  [i=1, ++i, ++i, ++i, ++i, ++i, ++i, ++i, i=1, 1, ++i, ++i, ++i, ++i, ++i, ++i, ++i, 1],
  //[, , , , , , , , , 9, 10, 11, 12, 13, 10, 14, 15, 9],
  [, , , , , , , , , ++i, ++i, ++i, ++i, ++i, 10, ++i, ++i, 9],
  //[, , , , , , , , 16, 16, , , , 17, , , 18, 16],
  [, , , , , , , , ++i, i, , , , ++i, , , ++i, 16],
];

var instruments = [
  //[3, 192, 128, 0, 0, 11, 133, 52, 1, 63, 215, 119, 158, 0, 0, 0, 96, 6, 1, 3, 2, 93, 0, 28, 0, 0, 124, 1],
  //[3, 146, 140, 0, 0, 224, 128, 3, 0, 144, 192, 57, 95, 0, 0, 3, 179, 5, 1, 2, 16, 63, 153, 29, 0, 0, 125, 1],
  //[0, 23, 130, 0, 0, 11, 129, 35, 0, 31, 158, 158, 158, 0, 0, 0, 51, 2, 1, 2, 58, 239, 0, 59, 0, 0, 157, 2],
  //[1, 192, 128, 11, 133, 52, 1, 63, 215, 119, 158, 0, 96, 6, 3, 2, 93, 0, 28, 124, 1],
  //[1, 146, 140, 224, 128, 3, 0, 144, 192, 57, 95, 1, 179, 5, 2, 16, 63, 153, 29, 125, 1],
  //[0, 23, 130, 11, 129, 35, 0, 31, 158, 158, 158, 0, 51, 2, 2, 58, 239, 0, 59, 157, 2],
  [1, 192, 14, 46, 1, 63, 215, 119, 158, 0, 6, 3, 2, 93, 0, 28, 124, 1],
  [1, 192, 224, 12, 0, 144, 192, 57, 95, 1, 6, 2, 16, 63, 153, 27, 125, 1],
  [0, 23, 11, 35, 0, 31, 158, 158, 158, 0, 2, 2, 58, 239, 0, 59, 157, 2],
];

wave.set(
  [82,73,70,70,36,43,153,1,87,65,86,69,102,109,116,32,16,0,0,0,1,0,2,0,68,172,0,
    0,16,177,2,0,4,0,16,0,100,97,116,97,0,43,153,1]
);

// Array of oscillator functions


//var asfasf = value => 0.003959503758 * Math.pow(2, (value - 256) / 12);

// Do in function for better performance
(()=>{
for (var i = 0; i < 3; i++) { // numChannels: 3  // Number of channels
  var n, c1, c2, o1t, o2t; // TODO: reuse o2t
  //var j;
  //var j2;
  var e;
  var mOscillators = [
      value => Math.sin(value * 6.283184),
    value => value % 1 * 4 < 2 ? value % 1 * 4 - 1  : 3 - value % 1 * 4
];
  var chnBuf = new Int32Array(mNumWords),
    instr = instruments[i];
  var low = 0, band = 0;
  for (var p = 0; p <= 18; p++) { // mLastRow == 18
    for (var row = 0; row < patternLen; row++) {
      var dist = instr[14] * 0.00001,
        dly = instr[17] * rowLen & ~1;  // Must be an even number
      // Calculate start sample number for this row in the pattern
      var rowStartSample = (p * patternLen + row) * rowLen;
      // Generate notes for this pattern row
      for (var col = 0; col < 4; ++col) {
        //n = patterns[i][p] ? columns[patterns[i][p] - 1][row + col * patternLen] + 106 : 0; // TODO: Keep up to date with lowestnote-1
        if (n = patterns[i][p] ? columns[patterns[i][p] - 1][row + col * patternLen] + 106 : 0) {
          //var ;
          //var asf = rowStartSample * 2;
          // Re-trig oscillators
          c1 = 0, c2 = 0;
          // Generate one note (attack + sustain + release)
          for (var j = 0,
                 j2 = 0,
                 attack = 4 * instr[6] * instr[6],
            sustain = 4 * instr[7] * instr[7],
            release = 4 * instr[8] * instr[8],
                 asf = rowStartSample * 2; j < attack + sustain + release; j++, j2++, asf += 2) {
            if (j2 >= 0) {
              j2 -= rowLen * 4;
              // Calculate note frequencies for the oscillators
              // 0.003959503758 OSC1_SEMI
              o2t = (o1t = 0.0039595 * Math.pow(2, (n - 128) / 12)) * (1 + .0008 * instr[3]); // instr[4] - 256
              //o2t = 0.0039595 * Math.pow(2, (n - 128) / 12) * (1 + .0008 * instr[5]); // instr[4] - 256
              //o1t = asfasf(n + instr[2]);
              //o2t = asfasf(n + instr[4]) * (1 + .0008 * instr[5]);
            }
            e = j < attack ? j / attack : j >= attack + sustain ? 1 - (j - attack - sustain) / release : 1;
            // Oscillator 1 + 2 + Noise oscillator
            chnBuf[asf] += (
              mOscillators[instr[0]](c1 += o1t) * instr[1] // osc1 * o1vol
              + mOscillators[0](c2 += instr[4] ? e * e * o2t : o2t) * instr[2] // osc2 * o2vol
              + (2 * Math.random() - 1) * instr[5]
            ) * 80 * e | 0;
          }
        }
      }

      // Perform effects for this pattern row
      for (var j = 0; j < rowLen; j++) {
        // Dry mono-sample
        c1 = chnBuf[o2t = (rowStartSample + j) * 2];
        e = 1.5 * Math.sin(
          instr[12] * 0.00308 * // .003079991863530159 = 43.23529 * 3.141592 / 44100
          //       oscLFO                lfoFreq          LFO_AMT = 96
          //(mOscillators[instr[9]](.125 / rowLen * j2) * 96 / 512 + 0.5)
          (mOscillators[instr[9]](Math.pow(2, instr[10] - 9) / rowLen * o2t) * 96 / 512 + 0.5)

        );
        low += e * band;
        o1t = (1 - instr[13] / 255) * (c1 - band) - low; // q
        band += e * o1t;
        c1 = instr[11] == 3 ? band : instr[11] == 1 ? o1t : low; // fxFilter
        // Distortion
        if (dist) {
          c1 *= dist;
          c1 = c1 < 1 ? c1 > -1 ? mOscillators[0](c1 / 4) : -1 : 1;
          //c1 = c1 < 1 ? c1 > -1 ? Math.sin(c1 * .25 * 6.283184) : -1 : 1;
          c1 /= dist;
        }
        c2 = c1 *= instr[15] / 64; // Drive + Paning
        if (o2t >= dly) { // Delay is always done, since it does not need sound input
          c2 += chnBuf[o2t - dly + 1] * instr[16] / 255; // TODO: dlyAmt
          c1 += chnBuf[o2t - dly] * instr[16] / 255; // TODO: dlyAmt
        }
        mMixBuf[o2t] += chnBuf[o2t] = c2 | 0; // Store in stereo channel buffer (needed for the delay effect)
        mMixBuf[o2t + 1] += chnBuf[o2t + 1] = c1 | 0; // ...and add to stereo mix buffer
      }
    }
  }
}
})();

// Append actual wave data
for (i = 0, j = 44; i < mNumWords; i++) {
  // Note: We clamp here
  asf = mMixBuf[i];
  asf = asf < -32767 ? -32767 : (asf > 32767 ? 32767 : asf);
  wave[j++] = asf & 255;
  wave[j++] = (asf >> 8) & 255;
}

// The song as an audio element; it plays from the first click (browsers start audio only after a
// user gesture). The intro's time is performance.now() from that click, not audio.currentTime:
// currentTime moves in steps of the audio callback, so at high frame rates frames repeat a time,
// and with it the path tracer's noise, which the temporal filter then can't average out
audio = new Audio;
audio.src = URL.createObjectURL(new Blob([wave], {type: `audio/wav`}));
start = 0;
onclick = () => start = start || (audio.play(), performance.now());

// F is the canvas from intro.html
F.style.position = `fixed`;
F.style.cursor = `none`;
F.style.left = F.style.top = 0;
F.width = 1920;
F.height = 1080;

gl = F.getContext(`webgl2`);
// Short aliases for the context's methods: the build writes the alias loop here and renames
// the calls that are safe with it (manchego.yaml webgl_aliases)
CODE_WEBGL_ALIASES;

// Inside with (gl) the context's methods are called bare: the WEBGL magic comment marks
// each call on gl, which the build writes as its alias or its full name.
with (gl) {

  // Float render targets
  /*@WEBGL_GET_EXTENSION EXT_color_buffer_float*/ // Variants of gl.getExtension(`EXT_color_buffer_float`)
  buffer = /*@WEBGL*/.createBuffer();

  // The shaders: common (the version line, precision and the uniforms) in front of each
  programs = [`CODE_PARTICLES`, `CODE_SCENE`, `CODE_BLUR`, `CODE_POST`];
  for (j = 0; j < 4; j++) {
    /*@WEBGL*/.shaderSource(i = /*@WEBGL*/.createShader(gl.FRAGMENT_SHADER), `CODE_COMMON` + programs[j]);
    /*@WEBGL*/.shaderSource(k = /*@WEBGL*/.createShader(gl.VERTEX_SHADER), `#version 300 es\nin vec4 p;void main(){gl_Position=p;}`);
    /*@WEBGL*/.compileShader(i);
    /*@WEBGL*/.compileShader(k);
    /*@WEBGL*/.attachShader(programs[j] = /*@WEBGL*/.createProgram(), i);
    /*@WEBGL*/.attachShader(programs[j], k);
    /*@WEBGL*/.linkProgram(programs[j]);
    /*@DEBUG*/
    if (!/*@WEBGL*/.getProgramParameter(programs[j], gl.LINK_STATUS))
      throw new Error(/*@WEBGL*/.getShaderInfoLog(i) + /*@WEBGL*/.getProgramInfoLog(programs[j]));
    /*@END_DEBUG*/
  }

  // Nine framebuffers of three float textures each (textures 3n, 3n+1, 3n+2):
  //   0-5  the scene's last six frames (lighting, motion, albedo)
  //   6    the blur's intermediate
  //   7-8  the physics, taking turns (58x1: position, velocity)
  // and six with only a frame's lighting (9-14), for the second blur: it reads the frame's albedo,
  // which WebGL 2 doesn't allow while the albedo is attached to the framebuffer drawn into (the
  // release drew into 0-5, so its second blur never ran in today's browsers)
  framebuffers = [];
  textures = [];
  for (i = 0; i < 15; i++) {
    framebuffers.push(k = /*@WEBGL*/.createFramebuffer());
    /*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, k);
    if (i > 8)
      /*@WEBGL*/.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, textures[i * 3 - 27], 0);
    else for (j = 0; j < 3; j++) {
      textures.push(k = /*@WEBGL*/.createTexture());
      /*@WEBGL*/.bindTexture(gl.TEXTURE_2D, k);
      /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
      /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      /*@WEBGL*/.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, i > 6 ? 58 : 1920, i > 6 ? 1 : 1080, 0, gl.RGBA, gl.FLOAT, null);
      /*@WEBGL*/.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0 + j, gl.TEXTURE_2D, k, 0);
    }
  }

  // The triangle covering the screen; the only attribute gets location 0
  /*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, buffer);
  /*@WEBGL_BUFFER_DATA*/ // Variants of gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([1, 1, 1, -3, -3, 1]), gl.STATIC_DRAW)
  /*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of gl.vertexAttribPointer(0, 2, gl.FLOAT, 0, 0, 0)
  /*@WEBGL*/.enableVertexAttribArray(0);

  // One pass: a program drawn into a framebuffer (an index past the list: the canvas) with the
  // given textures on units 0, 1, ... (the uniforms A, B, ...) and X. outputs 1 or 2 turn on the
  // framebuffer's second (and third) output for the next time it is drawn into
  pass = (program, framebuffer, inputs, x, outputs) => {
    /*@WEBGL*/.useProgram(program);
    /*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, buffer);
    /*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, framebuffers[framebuffer] || null);
    for (i = 0; i < inputs.length; i++) {
      /*@WEBGL*/.activeTexture(gl.TEXTURE0 + i);
      /*@WEBGL*/.bindTexture(gl.TEXTURE_2D, textures[inputs[i]]);
      /*@WEBGL*/.uniform1i(/*@WEBGL*/.getUniformLocation(program, `$A$B$C$D$E$F$G$H$I$J$x`[i]), i);
    }
    /*@WEBGL*/.uniform2fv(/*@WEBGL*/.getUniformLocation(program, `X`), x);
    /*@WEBGL*/.drawArrays(gl.TRIANGLES, 0, 3);
    outputs == 1 && /*@WEBGL*/.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1]);
    outputs == 2 && /*@WEBGL*/.drawBuffers([gl.COLOR_ATTACHMENT0, gl.COLOR_ATTACHMENT1, gl.COLOR_ATTACHMENT2]);
  };

  // A frame. frame counts the frames (from 5), last is the previous frame's time (0 until the click)
  frame = 4;
  last = 0;
  (render = () => {
    j = 0;
    // physics: from the other physics framebuffer into this one
    pass(programs[j++], (k = ++frame) % 2 + 7, [(frame + 1) % 2 * 3 + 21, (frame + 1) % 2 * 3 + 22],
      [last, time = start && (performance.now() - start) * .001], 1);
    // the scene into this frame's framebuffer, with the new sphere positions and velocities
    pass(programs[j++], frame % 6, [frame % 2 * 3 + 21, (frame - 1) % 2 * 3 + 21], [last, last = time], 2);
    // blur horizontally into framebuffer 6, then vertically back, multiplied with the albedo
    pass(programs[j], 6, [frame % 6 * 3], [1, 0]);
    pass(programs[j++], frame % 6 + 9, [18, frame % 6 * 3 + 2], [0, 1]);
    // post onto the canvas: this frame's lighting and motion, then the five frames before it
    pass(programs[j++], 15, [
      k % 6 * 3, k % 6 * 3 + 1,
      --k % 6 * 3, k % 6 * 3 + 1,
      --k % 6 * 3, k % 6 * 3 + 1,
      --k % 6 * 3, k % 6 * 3 + 1,
      --k % 6 * 3, k % 6 * 3 + 1,
      --k % 6 * 3
    ], [0, 1]);
    requestAnimationFrame(render);
  })();
}
