// rg = densidade de cada tinta; ba = posição anterior do mouse
float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x),
               mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

float field(vec2 p) {
    return noise(p * 1.6 + iTime * 0.05) + 0.5 * noise(p * 3.7 - iTime * 0.08) + 0.22 * noise(p * 8.1 + iTime * 0.12);
}

// Rotacional de um campo escalar: velocidade sem divergência, como num fluido
vec2 curl(vec2 p) {
    float e = 0.01;
    float x = field(p + vec2(0, e)) - field(p - vec2(0, e));
    float y = field(p + vec2(e, 0)) - field(p - vec2(e, 0));
    return vec2(x, -y) / (2.0 * e);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 res = iResolution.xy;
    float dt = min(iTimeDelta, 0.05);
    vec2 p = fragCoord / res.y;
    vec2 mouse = iMouse.xy / res.y;
    vec2 prev = iFrame == 0 ? mouse : texelFetch(iChannel0, ivec2(0), 0).ba;
    vec2 push = clamp((mouse - prev) / max(dt, 0.004), -3.0, 3.0);

    vec2 v = curl(p) * 0.075;
    v += push * 0.5 * exp(-dot(p - mouse, p - mouse) * 60.0);
    vec2 dye = texture(iChannel0, (fragCoord - v * dt * res.y) / res).rg;
    dye *= exp(-dt * 0.16);

    float aspect = res.x / res.y;
    vec2 s1 = vec2(aspect * (0.30 + 0.16 * sin(iTime * 0.23)), 0.5 + 0.30 * cos(iTime * 0.31));
    vec2 s2 = vec2(aspect * (0.70 + 0.16 * cos(iTime * 0.19)), 0.5 + 0.30 * sin(iTime * 0.27));
    float start = iFrame < 2 ? 25.0 : 1.0; // já começa com tinta na tela
    dye.r += dt * start * 1.1 * exp(-dot(p - s1, p - s1) * 38.0);
    dye.g += dt * start * 1.1 * exp(-dot(p - s2, p - s2) * 38.0);
    dye += vec2(0.7, 0.5) * dt * length(push) * exp(-dot(p - mouse, p - mouse) * 160.0);
    fragColor = vec4(min(dye, 2.0), mouse);
}
