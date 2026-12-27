float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x),
               mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

float fbm(vec2 p) {
    float v = 0.0, a = 0.5;
    for (int i = 0; i < 4; i++) {
        v += a * noise(p);
        p = mat2(1.6, 1.2, -1.2, 1.6) * p;
        a *= 0.5;
    }
    return v;
}

// Cortinas de luz: a borda inferior ondula e a luz se dissolve para cima.
vec3 aurora(vec2 p, float t) {
    vec3 col = vec3(0.0);
    for (int i = 0; i < 4; i++) {
        float k = float(i);
        float x = p.x * (0.9 + k * 0.25) + k * 3.7;
        float warp = fbm(vec2(x * 0.9 + t * 0.05, t * 0.04 + k)) - 0.5;
        float base = 0.20 + k * 0.10 + warp * 0.55;
        float h = p.y - base;
        float rays = 0.45 + 0.55 * noise(vec2((x + warp * 1.5) * 16.0, t * 0.35 + k * 5.0));
        float glow = smoothstep(-0.05, 0.02, h) * exp(-max(h, 0.0) * (3.6 - k * 0.4)) * rays;
        float patches = smoothstep(0.25, 0.75, fbm(vec2(x * 0.7 - t * 0.03, k * 9.0)));
        col += mix(cor_base, cor_topo, smoothstep(0.0, 0.5, h)) * glow * patches * (0.62 - k * 0.09);
    }
    return col * intensidade;
}

vec3 stars(vec2 p) {
    vec2 g = p * 90.0, id = floor(g);
    float h = hash(id);
    float d = length(fract(g) - 0.5 - (vec2(hash(id + 7.1), hash(id + 3.3)) - 0.5) * 0.6);
    float tw = 0.65 + 0.35 * sin(iTime * (1.0 + h * 3.0) + h * 40.0);
    return vec3(0.8, 0.9, 1.0) * step(0.93, h) * smoothstep(0.14, 0.0, d) * tw * (h - 0.9) * 10.0;
}

vec3 sky(vec2 p, float t) {
    vec3 col = mix(vec3(0.02, 0.05, 0.10), vec3(0.005, 0.01, 0.03), smoothstep(0.0, 0.9, p.y));
    return col + stars(p) * smoothstep(0.05, 0.4, p.y) + aurora(p, t);
}

float ridge(float x) {
    return 0.05 + 0.13 * fbm(vec2(x * 1.7 + 4.0, 1.0)) + 0.012 * noise(vec2(x * 28.0, 3.0));
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 p = (fragCoord - vec2(0.5, 0.30) * iResolution.xy) / iResolution.y;
    p.x += (iMouse.x / iResolution.x - 0.5) * 0.08;
    float t = iTime * velocidade;
    bool water = p.y < 0.0;
    vec2 q = p;
    if (water) {
        // Reflexo com ondulação que cresce em direção ao observador
        q.y = -p.y * 1.15;
        q.x += (noise(vec2(p.x * 9.0, p.y * 70.0 + t * 0.7)) - 0.5) * 0.06 * smoothstep(0.0, 0.3, -p.y);
    }
    float m = ridge(q.x);
    vec3 col = sky(q, t);
    vec3 rock = vec3(0.006, 0.012, 0.022) + cor_base * 0.012;
    col = mix(rock, col, smoothstep(m - 0.002, m + 0.002, q.y));
    if (water) {
        col = col * vec3(0.50, 0.60, 0.68) * (1.0 - 0.9 * smoothstep(0.0, 0.42, -p.y));
        col += vec3(0.002, 0.006, 0.012);
    } else {
        col += cor_base * 0.035 * exp(-p.y * 14.0); // névoa na margem
    }
    col = 1.0 - exp(-col * 1.5);
    col += (hash(fragCoord + fract(iTime)) - 0.5) / 255.0; // evita faixas no degradê
    fragColor = vec4(col, 1.0);
}
