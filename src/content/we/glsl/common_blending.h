float vvLum(vec3 c) { return dot(c, vec3(0.3, 0.59, 0.11)); }
vec3 vvClip(vec3 c) {
    float l = vvLum(c), n = min(c.r, min(c.g, c.b)), x = max(c.r, max(c.g, c.b));
    if (n < 0.0) c = l + (c - l) * l / (l - n);
    if (x > 1.0) c = l + (c - l) * (1.0 - l) / (x - l);
    return c;
}
vec3 vvSetLum(vec3 c, float l) { return vvClip(c + l - vvLum(c)); }
float vvSat(vec3 c) { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
vec3 vvSetSat(vec3 c, float s) {
    float n = min(c.r, min(c.g, c.b)), d = vvSat(c);
    return d > 0.0 ? (c - n) * s / d : vec3(0.0);
}
vec3 BlendScreen(vec3 a, vec3 b) { return 1.0 - (1.0 - a) * (1.0 - b); }
vec3 BlendOverlay(vec3 a, vec3 b) { return mix(2.0 * a * b, 1.0 - 2.0 * (1.0 - a) * (1.0 - b), step(0.5, a)); }
vec3 BlendSoftLight(vec3 a, vec3 b) {
    return mix(2.0 * a * b + a * a * (1.0 - 2.0 * b), sqrt(a) * (2.0 * b - 1.0) + 2.0 * a * (1.0 - b), step(0.5, b));
}
vec3 BlendColorDodge(vec3 a, vec3 b) { return min(a / max(1.0 - b, 1e-5), 1.0); }
vec3 BlendColorBurn(vec3 a, vec3 b) { return max(1.0 - (1.0 - a) / max(b, 1e-5), 0.0); }
vec3 BlendVividLight(vec3 a, vec3 b) {
    return mix(BlendColorBurn(a, 2.0 * b), BlendColorDodge(a, 2.0 * (b - 0.5)), step(0.5, b));
}
vec3 BlendReflect(vec3 a, vec3 b) { return min(a * a / max(1.0 - b, 1e-5), 1.0); }
vec3 vvBlend(int m, vec3 a, vec3 b) {
    if (m == 1) return min(a, b);
    if (m == 2) return a * b;
    if (m == 3) return BlendColorBurn(a, b);
    if (m == 4 || m == 20) return max(a + b - 1.0, 0.0);
    if (m == 6) return max(a, b);
    if (m == 7) return BlendScreen(a, b);
    if (m == 8) return BlendColorDodge(a, b);
    if (m == 9) return min(a + b, 1.0);
    if (m == 11) return BlendOverlay(a, b);
    if (m == 12) return BlendSoftLight(a, b);
    if (m == 13) return BlendOverlay(b, a);
    if (m == 14) return BlendVividLight(a, b);
    if (m == 15) return clamp(a + 2.0 * b - 1.0, 0.0, 1.0);
    if (m == 16) return mix(min(a, 2.0 * b), max(a, 2.0 * (b - 0.5)), step(0.5, b));
    if (m == 17) return step(0.5, BlendVividLight(a, b));
    if (m == 18) return abs(a - b);
    if (m == 19) return a + b - 2.0 * a * b;
    if (m == 21) return BlendReflect(a, b);
    if (m == 22) return BlendReflect(b, a);
    if (m == 23) return min(a, b) - max(a, b) + 1.0;
    if (m == 24) return (a + b) * 0.5;
    if (m == 25) return 1.0 - abs(1.0 - a - b);
    if (m == 26) return vvSetLum(vvSetSat(b, vvSat(a)), vvLum(a));
    if (m == 27) return vvSetLum(vvSetSat(a, vvSat(b)), vvLum(a));
    if (m == 28) return vvSetLum(b, vvLum(a));
    if (m == 29) return vvSetLum(a, vvLum(b));
    if (m == 30) return vec3(max(a.x, max(a.y, a.z))) * b;
    if (m == 32) return a + a * b;
    return b;
}
vec3 ApplyBlending(int m, vec3 a, vec3 b, float o) {
    if (m == 5) return min(a, b);
    if (m == 10) return max(a, b);
    if (m == 31) return a + b * o;
    return mix(a, vvBlend(m, a, b), o);
}
#define BlendNormal(a, b) (b)
#define BlendMultiply(a, b) ((a) * (b))
#define BlendAdd(a, b) min((a) + (b), vec3(1.0))
#define BlendLighten(a, b) max(a, b)
#define BlendDarken(a, b) min(a, b)
#define BlendDifference(a, b) abs((a) - (b))
#define BlendHardLight(a, b) BlendOverlay(b, a)
#define BlendOpacity(a, b, F, O) mix(a, F(a, b), O)
