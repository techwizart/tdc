// The directives below are written to hide from a plain text search.
#  include "shaders/lib/noise.glsl"
/* a comment */ # /* another one */ include <shaders/lib/hash.glsl>
uniform float uGain;
out vec4 fragColor;
void main() {
    vec4 c = texture(sTD2DInputs[0], vUV.st);
    fragColor = TDOutputSwizzle(vec4(c.rgb * uGain * noise(vUV.st), c.a));
}
