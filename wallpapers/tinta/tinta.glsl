void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec2 e = 1.5 / iResolution.xy;
    vec2 d = texture(iChannel0, uv).rg;
    float dx = dot(texture(iChannel0, uv + vec2(e.x, 0)).rg - texture(iChannel0, uv - vec2(e.x, 0)).rg, vec2(1.0));
    float dy = dot(texture(iChannel0, uv + vec2(0, e.y)).rg - texture(iChannel0, uv - vec2(0, e.y)).rg, vec2(1.0));
    vec3 n = normalize(vec3(-dx, -dy, 0.12));

    vec2 k = 1.0 - exp(-d * 2.2);
    vec3 ink = (cor_a * k.r + cor_b * k.g) / max(k.r + k.g, 1e-3);
    vec3 col = mix(fundo, ink, clamp(k.r + k.g, 0.0, 1.0));
    col *= 0.86 + 0.22 * dot(n, normalize(vec3(-0.4, 0.6, 0.7)));
    col += 0.10 * pow(max(n.z, 0.0), 40.0) * (k.r + k.g) * 0.3;
    fragColor = vec4(col, 1.0);
}
