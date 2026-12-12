precision highp float;

// Every shader gets the same inputs, even the ones that don't use all of them: two textures and
// X, the time (scene, post) or the blur direction (blur)
uniform sampler2D S;
uniform sampler2D R;
uniform vec2 X;
