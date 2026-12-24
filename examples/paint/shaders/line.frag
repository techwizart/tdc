// The area around a line, or only its edge. No operator draws a thick line between two moving points.
uniform vec4 uLine;  // from x y, to x y: 0..1 on the picture
uniform vec4 uBrush; // radius, width of the edge (0: the whole area), strength, softness; all lengths as parts of the height
out vec4 fragColor;

void main()
{
    vec2 size = uTD2DInfos[0].res.zw;
    vec2 wide = vec2(size.x / size.y, 1.0);
    vec2 p = vUV.st * wide;
    vec2 a = uLine.xy * wide;
    vec2 ab = uLine.zw * wide - a;
    float square = dot(ab, ab);
    float along = square > 0.0 ? clamp(dot(p - a, ab) / square, 0.0, 1.0) : 0.0;
    float d = length(p - a - along * ab);
    float pixel = 1.0 / size.y;
    float area = 1.0 - smoothstep(uBrush.x * (1.0 - uBrush.w) - pixel, uBrush.x + pixel, d);
    float hole = uBrush.y > 0.0 ? 1.0 - smoothstep(uBrush.x - uBrush.y - pixel, uBrush.x - uBrush.y + pixel, d) : 0.0;
    fragColor = TDOutputSwizzle(vec4(uBrush.z * max(area - hole, 0.0)));
}
