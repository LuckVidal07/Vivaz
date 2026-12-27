#define TAU 6.2831853

float level(float x) {
    // Escala quase logarítmica: dá mais espaço aos graves
    return clamp(texture(iAudio, vec2(mix(0.004, 0.62, x * x), 0.25)).r * sensibilidade, 0.0, 1.0);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 p = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    float beat = clamp(iBass * sensibilidade, 0.0, 1.0);
    float r = length(p);
    float a = atan(p.x, p.y) / TAU; // zero no topo, espelhado dos dois lados
    float side = abs(a) * 2.0;

    vec3 col = mix(vec3(0.045, 0.045, 0.075), vec3(0.012, 0.012, 0.022), smoothstep(0.0, 0.9, r));
    float n = floor(barras * 0.5);
    float cell = side * n;
    float id = min(floor(cell), n - 1.0);
    float x = (id + 0.5) / n;
    float v = level(x);
    vec3 tint = mix(cor_a, cor_b, x);

    float inner = 0.20 + 0.025 * beat;
    float outer = inner + 0.008 + v * 0.20;
    float px = 1.5 / iResolution.y;
    float across = abs(fract(cell) - 0.5) * TAU * 0.5 * r / n;
    float half_w = 0.30 * TAU * 0.5 * inner / n;
    float bar = smoothstep(half_w + px, half_w, across)
              * smoothstep(inner - px, inner, r) * smoothstep(outer + px, outer, r);
    col = mix(col, tint, bar);
    // Brilho em volta das barras
    float smooth_v = level(clamp(side, 0.0, 1.0));
    vec3 halo = mix(cor_a, cor_b, side);
    col += halo * 0.30 * smooth_v * exp(-abs(r - inner - smooth_v * 0.1) * 9.0) * step(inner, r);

    // Anel com a forma de onda no interior
    float wave = texture(iAudio, vec2(fract(side * 0.5), 0.75)).r - 0.5;
    float ring = abs(r - (inner - 0.035 + wave * 0.05));
    col += halo * 0.8 * smoothstep(0.0025 + px, 0.0005, ring);
    col += mix(cor_a, cor_b, 0.5) * 0.12 * beat * smoothstep(inner, 0.0, r);

    fragColor = vec4(col, 1.0);
}
