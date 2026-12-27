// s is the canvas created in the HTML. We set it to the correct size and pin
// it to the top left corner.
s.style.position = 'fixed';
// In JavaScript assigning something to a variable returns the value assigned.
// We use this trick often to save byte here and there.
s.style.left = s.style.top = i = 0;
s.width = 1920;
s.height = 1080;

p = s.getContext('webgl');
// WebGL context commands are fairly long. Manchego writes a loop here that
// gives them short aliases (manchego.yaml webgl_aliases): it picks the letters,
// and the methods whose alias works in the browsers the mode names.
CODE_WEBGL_ALIASES;

// with() allows us to use the WebGL commands stored into p without "p.". This
// saves a lot of space. The WEBGL magic comment marks a call on p: the build
// writes it bare, as its alias or its full name.
with (p) {
  // By default WebGL textures are 8 bit, but we want 32 bit floating point
  // textures to get accurate fluid simulation
  /*@WEBGL_GET_EXTENSION OES_texture_float*/ // Variants of p.getExtension('OES_texture_float')
  /*@WEBGL_GET_EXTENSION OES_texture_float_linear*/ // Variants of p.getExtension('OES_texture_float_linear')

  // Here we compile the WebGL shaders which will perform the actual simulation
  // and create two textures. We need one texture to read the previous state of
  // the simulation and another one to write the new state into.
  b = [];
  r = [];
  f = /*@WEBGL*/.createProgram();
  // GLSL shader code: Manchego fills in the minified scene.glsl here.
  [
    `CODE_SCENE`,
    'attribute vec4 p;void main(){gl_Position=p;}'
  ].map(
    // Lambda function gets executed twice, once for fragment and once for
    // vertex shader. This neatly allows us to create the two textures at the
    // same time, despite them really having nothing to do with each other.
    a => {
      // Shaders
      /*@WEBGL*/.shaderSource(g = /*@WEBGL*/.createShader(35632 + i), a);
      /*@WEBGL*/.compileShader(g);
      /*@WEBGL*/.attachShader(f, g);

      // Textures
      /*@WEBGL*/.bindFramebuffer(36160, b[i] = /*@WEBGL*/.createFramebuffer());
      /*@WEBGL*/.bindTexture(3553, r[i] = /*@WEBGL*/.createTexture());
      /*@WEBGL*/.texParameteri(3553, g = 10240, 9729);
      /*@WEBGL*/.texParameteri(3553, ++g, 9729);
      /*@WEBGL*/.texParameteri(3553, ++g, 33071);
      /*@WEBGL*/.texParameteri(3553, ++g, 33071);
      /*@WEBGL*/.texImage2D(3553, 0, 6408, 1920, 1080, 0, 6408, 5126, null);
      /*@WEBGL*/.framebufferTexture2D(36160, 36064, 3553, r[i++], 0);

      // Use SpeechSynthesis API supported by all modern browsers to read out
      // the shader source code to provide some audio for the intro. Browser
      // will automatically queue multiple calls to be read in sequence and not
      // simultaneously.
      speechSynthesis.speak(new SpeechSynthesisUtterance(a))
    }
  );
  // Initializing the WebGL to render the shaders
  /*@WEBGL*/.linkProgram(f);
  /*@WEBGL*/.bindBuffer(34962, /*@WEBGL*/.createBuffer());
  /*@WEBGL_BUFFER_DATA*/ // Variants of p.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044)
  /*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of p.vertexAttribPointer(0, 2, 5126, 0, 0, 0)
  /*@WEBGL*/.enableVertexAttribArray(i = 0);

  // Here we create function, assign it to variable g which can then be called
  // recursively using requestAnimationFrame() call to produce smooth
  // animation.
  (
    g = a => [
      // Fluid simulation has three different steps and this array tells the
      // order they are called in. Finally there is 0 which renders the fluid.
      // requestAnimationFrame() is called from within the array to avoid
      // having multiple lines in this function saving few bytes. It actually
      // returns positive number, but 0 * N is always 0.
      3,
      1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
      1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
      2,
      0 * requestAnimationFrame(g)
    ].map(
      // The actual WebGL draw call that is called once for each value in the
      // array above per frame.
      a => {
        /*@WEBGL*/.useProgram(f);
        /*@WEBGL*/.activeTexture(33984);
        // Picking the texture we are reading from
        /*@WEBGL*/.bindTexture(3553, r[i % 2]);
        // Picking the texture buffer we are writing to. If we are rendering
        // the fluid, it needs to be null.
        /*@WEBGL*/.bindFramebuffer(36160, a ? b[++i % 2] : null);
        /*@WEBGL*/.drawArrays(4,
            // Evaluates to 0. The shader gets step number, simulation
            // iteration that is used to represent time and resolution as
            // inputs. You could hardcode shader to use fixed resolution, but
            // defining it here shaved off a byte or two.
            /*@WEBGL*/.uniform1i(/*@WEBGL*/.getUniformLocation(f, `e`), /*@WEBGL*/.uniform4fv(/*@WEBGL*/.getUniformLocation(f, `r`), [a, i, 1920, 1080])),
          3)
    })
  )()
}
