// Knits & Sips: a path traced still image. The canvas F (in intro.html) stays nearly invisible
// while the scene shader adds one sample per pixel per draw into a float texture; the post shader
// tone maps the average onto the canvas every frame. After 396 samples the canvas is shown.
// (An opacity of 0 instead of .001 made the browser crash, maybe because it skipped drawing.)

gl = F.getContext(`webgl`);
// Short aliases for the context's methods: the build writes the alias loop here and renames
// the calls that are safe with it (manchego.yaml webgl_aliases)
CODE_WEBGL_ALIASES;

// Inside with (gl) the context's methods are called bare. The WEBGL magic comment marks each
// call on gl, which the build writes as its alias or full name. The gl.CONSTANT names become
// numbers (js_minify).
with (gl) {
  /*@WEBGL_GET_EXTENSION OES_texture_float*/ // Variants of gl.getExtension(`OES_texture_float`)

  // The triangle covering the screen; the only attribute gets location 0
  /*@WEBGL*/.bindBuffer(gl.ARRAY_BUFFER, /*@WEBGL*/.createBuffer());
  /*@WEBGL_BUFFER_DATA*/ // Variants of gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([1, 1, 1, -3, -3, 1]), gl.STATIC_DRAW)
  /*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of gl.vertexAttribPointer(0, 2, gl.FLOAT, 0, 0, 0)
  /*@WEBGL*/.enableVertexAttribArray(0);

  // Per shader: a program, and a float texture with its framebuffer. The scene renders into one
  // texture while reading the other, so the two textures take turns (the post shader's pair is
  // the second of them)
  programs = [];
  textures = [];
  framebuffers = [];
  for (j = 0; j < 2; j++) {
    /*@WEBGL*/.shaderSource(f = /*@WEBGL*/.createShader(gl.FRAGMENT_SHADER), `CODE_COMMON` + [`CODE_SCENE`, `CODE_POST`][j]);
    /*@WEBGL*/.shaderSource(v = /*@WEBGL*/.createShader(gl.VERTEX_SHADER), `attribute vec4 p;void main(){gl_Position=p;}`);
    /*@WEBGL*/.compileShader(f);
    /*@WEBGL*/.compileShader(v);
    /*@WEBGL*/.attachShader(programs[j] = /*@WEBGL*/.createProgram(), f);
    /*@WEBGL*/.attachShader(programs[j], v);
    /*@WEBGL*/.linkProgram(programs[j]);
    /*@DEBUG*/
    if (!/*@WEBGL*/.getProgramParameter(programs[j], gl.LINK_STATUS))
      throw new Error(/*@WEBGL*/.getShaderInfoLog(f) + /*@WEBGL*/.getProgramInfoLog(programs[j]));
    /*@END_DEBUG*/

    // i counts on from the texture parameter names: it is 10244 when the drawing starts
    i = gl.TEXTURE_MAG_FILTER;
    /*@WEBGL*/.bindTexture(gl.TEXTURE_2D, textures[j] = /*@WEBGL*/.createTexture());
    /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, i++, gl.NEAREST); // TEXTURE_MAG_FILTER
    /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, i++, gl.NEAREST); // TEXTURE_MIN_FILTER
    /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, i++, gl.CLAMP_TO_EDGE); // TEXTURE_WRAP_S
    /*@WEBGL*/.texParameteri(gl.TEXTURE_2D, i++, gl.CLAMP_TO_EDGE); // TEXTURE_WRAP_T
    /*@WEBGL*/.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1920, 1080, 0, gl.RGBA, gl.FLOAT, null);
    /*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, framebuffers[j] = /*@WEBGL*/.createFramebuffer());
    /*@WEBGL*/.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, textures[j], 0);
  }

  // A frame: nine samples, then the tone mapped picture on the canvas. Until 396 samples are in
  // the next frame is asked for; then the canvas is shown (requestAnimationFrame instead of
  // setTimeout, which crashed often)
  (render = () => {
    for (j = 0; j < 9; j++) {
      /*@WEBGL*/.useProgram(programs[0]);
      /*@WEBGL*/.activeTexture(gl.TEXTURE0);
      /*@WEBGL*/.bindTexture(gl.TEXTURE_2D, textures[i % 2]);
      /*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, framebuffers[++i % 2]);
      /*@WEBGL*/.drawArrays(gl.TRIANGLES, 0, 3);
    }
    /*@WEBGL*/.useProgram(programs[1]);
    /*@WEBGL*/.activeTexture(gl.TEXTURE0);
    /*@WEBGL*/.bindTexture(gl.TEXTURE_2D, textures[i % 2]);
    /*@WEBGL*/.bindFramebuffer(gl.FRAMEBUFFER, null);
    /*@WEBGL*/.drawArrays(gl.TRIANGLES, 0, 3);
    i < 10640 ? requestAnimationFrame(render) : F.style.opacity = 1;
  })();
}
