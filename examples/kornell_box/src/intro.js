// Kornell Box: a 1280x720 canvas (in intro.html), one fullscreen triangle and the raytracer in
// scene.glsl, drawn 10 times a second with the time in its only uniform.

g = F.getContext(`webgl`);
// Short aliases for the context's methods: the build writes the alias loop here and renames
// the calls that are safe with it (manchego.yaml webgl_aliases)
CODE_WEBGL_ALIASES;

// Inside with (g) the context's methods are called bare: the WEBGL magic comment marks
// each call on g, which the build writes as its alias or its full name.
with (g) {

  // Compile and link the vertex shader (sadly we can't live without it) and the fragment shader,
  // which does all the work
  p = /*@WEBGL*/.createProgram();
  for (d of [[35633, `attribute vec4 a;void main(){gl_Position=a;}`], [35632, `CODE_SCENE`]]) { // VERTEX_SHADER, FRAGMENT_SHADER
      /*@WEBGL*/.shaderSource(s = /*@WEBGL*/.createShader(d[0]), d[1]);
      /*@WEBGL*/.compileShader(s);
      /*@WEBGL*/.attachShader(p, s);
      /*@DEBUG*/
      if (!/*@WEBGL*/.getShaderParameter(s, 35713)) throw new Error(/*@WEBGL*/.getShaderInfoLog(s)); // COMPILE_STATUS
      /*@END_DEBUG*/
  }

  // The triangle covering the screen; the only attribute gets location 0
  /*@WEBGL*/.bindBuffer(34962, /*@WEBGL*/.createBuffer()); // ARRAY_BUFFER
  /*@WEBGL_BUFFER_DATA*/ // Variants of g.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044) // STATIC_DRAW
  /*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of g.vertexAttribPointer(0, 2, 5126, 0, 0, 0) // FLOAT
  /*@WEBGL*/.enableVertexAttribArray(0);
  /*@WEBGL*/.linkProgram(p);
  /*@WEBGL*/.useProgram(p);

  // Main loop, 10 frames a second; the time starts at 2.2 and advances .2 a frame. The uniform is
  // named in a template literal so the build can rename it
  r = 2;
  setInterval(d => /*@WEBGL*/.drawArrays(4, /*@WEBGL*/.uniform1f(/*@WEBGL*/.getUniformLocation(p, `F`), r += .2), 3), 100); // TRIANGLES
}
