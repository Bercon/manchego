// A minimal WebGL 1 intro for manchego: one fullscreen triangle, one fragment shader, u_time.
onclick = d => {
onclick = 0;
c.width = P_W;
c.height = P_H;
c.style = `position:fixed;left:0;top:0;width:100vw;height:100vh`;
g = c.getContext(`webgl`);
// the build writes the WebGL alias loop here (manchego.yaml webgl_aliases)
CODE_WEBGL_ALIASES;
g.bindBuffer(34962, g.createBuffer()); // ARRAY_BUFFER
/*@WEBGL_BUFFER_DATA*/ // Variants of g.bufferData(34962, new Float32Array([1, 1, 1, -3, -3, 1]), 35044)
/*@WEBGL_VERTEX_ATTRIB_POINTER*/ // Variants of g.vertexAttribPointer(0, 2, 5126, 0, 0, 0)
g.enableVertexAttribArray(0);
p = g.createProgram();
for (d of [[35633, `attribute vec4 p;void main(){gl_Position=p;}`], [35632, `CODE_COMMON` + `CODE_SCENE`]]) {
    g.shaderSource(s = g.createShader(d[0]), d[1]);
    g.compileShader(s);
    g.attachShader(p, s);
    /*@DEBUG*/
    if (!g.getShaderParameter(s, 35713)) throw new Error(g.getShaderInfoLog(s));
    /*@END_DEBUG*/
}
g.linkProgram(p);
g.useProgram(p);
o = performance.now();
(f = d => {
    g.uniform1f(g.getUniformLocation(p, `u_time`), Math.min((performance.now() - o) / 1e3, P_LEN));
    g.drawArrays(4, 0, 3);
    requestAnimationFrame(f)
})()
}
