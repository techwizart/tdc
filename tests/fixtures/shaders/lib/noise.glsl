#include "shaders/lib/hash.glsl"
float noise(vec2 p) { return hash(floor(p)); }
