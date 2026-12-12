// Tone mapping of the averaged samples, with a little noise against banding
void main() {
  gl_FragColor = texture2D(A, gl_FragCoord.xy / vec2(1920,1080));
  gl_FragColor = vec4(gl_FragColor.xyz / (gl_FragColor.xyz + .1667) * 1.25 + D(gl_FragCoord.xxy) * .002, 1);
}
