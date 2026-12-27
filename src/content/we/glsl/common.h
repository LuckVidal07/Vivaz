#define M_PI 3.14159265359
#define M_PI_HALF 1.57079632679
#define M_PI_2 6.28318530718
#define SQRT_2 1.41421356237
#define SQRT_3 1.73205080756
vec3 hsv2rgb(vec3 c) {
    vec3 k = clamp(abs(fract(c.xxx + vec3(0.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
    return c.z * mix(vec3(1.0), k, c.y);
}
vec3 rgb2hsv(vec3 c) {
    float hi = max(c.r, max(c.g, c.b)), d = hi - min(c.r, min(c.g, c.b));
    float h = 0.0;
    if (d > 1e-6) {
        if (hi == c.r) h = (c.g - c.b) / d;
        else if (hi == c.g) h = (c.b - c.r) / d + 2.0;
        else h = (c.r - c.g) / d + 4.0;
    }
    return vec3(fract(h / 6.0), hi > 0.0 ? d / hi : 0.0, hi);
}
vec2 rotateVec2(vec2 v, float r) { return vec2(v.x * cos(r) - v.y * sin(r), v.x * sin(r) + v.y * cos(r)); }
float greyscale(vec3 c) { return dot(c, vec3(0.11, 0.59, 0.3)); }
