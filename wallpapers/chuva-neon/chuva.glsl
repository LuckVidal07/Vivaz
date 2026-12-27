float h1(float n) { return fract(sin(n * 127.1) * 43758.5453); }
vec3 h3(vec2 p) {
    vec3 a = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    a += dot(a, a.yxz + 33.33);
    return fract((a.xxy + a.yzz) * a.zyx);
}

// Discos de luz desfocados em três profundidades
vec3 city(vec2 p) {
    vec3 col = mix(vec3(0.05, 0.025, 0.09), vec3(0.008, 0.012, 0.03), smoothstep(-0.5, 0.45, p.y));
    for (int l = 0; l < 3; l++) {
        float k = float(l), s = 3.0 + k * 2.2;
        vec2 g = p * s + vec2(k * 7.3 + iTime * 0.012 * (k + 1.0), k * 3.1);
        vec2 id = floor(g);
        for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) {
            vec2 c = id + vec2(i, j);
            vec3 r = h3(c + k * 19.0);
            if (r.z < 0.35) continue;
            vec2 d = g - c - r.xy;
            float rad = 0.22 + 0.25 * r.x;
            float disc = smoothstep(rad, rad * 0.86, length(d));
            float rim = 0.7 + 0.5 * smoothstep(rad * 0.6, rad, length(d));
            float y = (c.y - k * 3.1) / s;
            float dens = smoothstep(0.38, -0.25, y);
            vec3 tint = r.z < 0.62 ? cor_a : (r.z < 0.88 ? cor_b : vec3(1.0, 0.72, 0.35));
            float flick = 0.85 + 0.15 * sin(iTime * (0.6 + r.y * 2.0) + r.x * 30.0);
            col += tint * disc * rim * dens * flick * (0.30 - k * 0.06);
        }
    }
    return col;
}

// Gotas que escorrem; devolve deslocamento da refração (xy) e rastro limpo (z)
vec3 sliding(vec2 uv, float t, float amount) {
    vec2 grid = vec2(12.0, 1.4);
    vec2 g = uv * grid;
    float col = floor(g.x);
    g.y += t * (0.18 + 0.12 * h1(col)) * 1.4 + h1(col + 5.0) * 10.0;
    vec2 id = floor(g), f = fract(g);
    vec3 r = h3(id + 3.0);
    if (r.z > amount) return vec3(0.0);
    float wob = sin(uv.y * 22.0 + r.x * 20.0) * 0.12;
    float x = 0.5 + (r.x - 0.5) * 0.5 + wob;
    float fall = fract(t * 0.22 + r.y);
    float y = 0.85 - 0.7 * (fall + 0.12 * sin(fall * 6.283) );
    vec2 d = (f - vec2(x, y)) / grid * 12.0;
    float drop = smoothstep(0.24, 0.05, length(d * vec2(1.0, 0.8)));
    float trail = smoothstep(0.16, 0.0, abs(d.x)) * smoothstep(-0.02, 0.05, f.y - y) * smoothstep(1.0, 0.5, f.y);
    vec2 beads = vec2(d.x, (fract(uv.y * 26.0) - 0.5) * 0.42);
    float bead = smoothstep(0.11, 0.02, length(beads)) * trail;
    return vec3(d * drop + beads * bead, max(trail, drop));
}

vec3 still(vec2 uv, float t, float amount) {
    vec2 g = uv * 34.0, id = floor(g);
    vec3 r = h3(id);
    vec2 d = fract(g) - 0.5 - (r.xy - 0.5) * 0.6;
    float life = fract(t * 0.05 + r.z);
    float m = smoothstep(0.30 * r.x + 0.06, 0.0, length(d)) * step(fract(r.z * 17.0), amount)
            * smoothstep(0.0, 0.05, life) * smoothstep(1.0, 0.6, life);
    return vec3(d * m, m);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 p = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    float t = iTime;
    vec3 a = sliding(p, t, chuva);
    vec3 b = sliding(p * 1.7 + 4.3, t * 1.1, chuva * 0.8);
    vec3 c = still(p, t, chuva * 0.75);
    vec2 n = a.xy + b.xy + c.xy;
    float clear = clamp(a.z + b.z * 0.7 + c.z, 0.0, 1.0);

    // A gota funciona como lente e inverte o que está atrás
    vec3 col = city(p - n * 1.8);
    vec3 fog = vec3(0.035, 0.035, 0.06) + col * 0.72;
    col = mix(fog, col * 1.15, clear);
    float spec = pow(clamp(dot(normalize(vec3(-n * 9.0, 1.0)), normalize(vec3(-0.5, 0.7, 0.6))), 0.0, 1.0), 18.0);
    col += spec * 0.35 * step(0.0005, dot(n, n));
    col *= 1.0 - 0.35 * dot(p, p);
    col = 1.0 - exp(-col * 1.7);
    fragColor = vec4(col, 1.0);
}
