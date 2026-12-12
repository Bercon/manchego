#version 300 es
precision highp float;
// X: two times (per shader: the previous and current music time, a blur direction or flags)
uniform vec2 X;
// The textures of a pass, on units 0, 1, 2, ... (the script binds them in this order)
uniform sampler2D A, B, C, D, E, F, G, H, I, J, x;
