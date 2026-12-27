vec4 vvGauss(vec2 u, vec2 d, int n, float s) {
    vec4 c = vec4(0.0);
    float t = 0.0;
    for (int i = -n; i <= n; i++) {
        float w = exp(-float(i * i) / (2.0 * s * s));
        c += texture(g_Texture0, u + d * float(i)) * w;
        t += w;
    }
    return c / t;
}
vec4 blur13a(vec2 u, vec2 d) { return vvGauss(u, d, 6, 2.6); }
vec4 blur7a(vec2 u, vec2 d) { return vvGauss(u, d, 3, 1.4); }
vec4 blur3a(vec2 u, vec2 d) { return vvGauss(u, d, 1, 0.8); }
vec3 blur13(vec2 u, vec2 d) { return blur13a(u, d).rgb; }
vec3 blur7(vec2 u, vec2 d) { return blur7a(u, d).rgb; }
vec3 blur3(vec2 u, vec2 d) { return blur3a(u, d).rgb; }
vec2 blurRotateVec2(vec2 v, float r) { return vec2(v.x * cos(r) - v.y * sin(r), v.x * sin(r) + v.y * cos(r)); }
vec4 vvRadial(vec2 u, vec2 c, float amt, int n, float s) {
    vec4 o = vec4(0.0);
    float t = 0.0;
    for (int i = -n; i <= n; i++) {
        float w = exp(-float(i * i) / (2.0 * s * s));
        o += texture(g_Texture0, c + blurRotateVec2(u - c, amt * float(i))) * w;
        t += w;
    }
    return o / t;
}
vec4 blurRadial13a(vec2 u, vec2 c, float a) { return vvRadial(u, c, a, 6, 2.6); }
vec4 blurRadial7a(vec2 u, vec2 c, float a) { return vvRadial(u, c, a, 3, 1.4); }
vec4 blurRadial3a(vec2 u, vec2 c, float a) { return vvRadial(u, c, a, 1, 0.8); }
