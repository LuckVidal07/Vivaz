const float CHAO = 0.235;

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

vec3 cidade(vec2 uv) {
    return texture(iChannel0, clamp(uv, vec2(0.001, CHAO + 0.001), vec2(0.999))).rgb;
}

const float MINI = 0.2;

// Cópias borradas que a cidade guarda embaixo do chão: 0 = halo curto, 1 = luz no ar
vec3 brilho(vec2 uv, float qual) {
    vec2 c = clamp(vec2(uv.x, (uv.y - CHAO) / (1.0 - CHAO)), 0.004, 0.996);
    return texture(iChannel0, (c + vec2(qual * 1.1, 0.0)) * MINI).rgb;
}

float gotas(vec2 p, float escala, float vel, float t) {
    p.x += p.y * 0.10;
    vec2 g = vec2(p.x * escala, p.y * escala * 0.055 + t * vel);
    float id = floor(g.x);
    g.y += hash(vec2(id, 3.0)) * 17.0;
    float h = hash(vec2(id, floor(g.y)));
    float f = fract(g.y);
    return step(0.62, h) * smoothstep(0.42, 0.0, abs(fract(g.x) - 0.5)) * smoothstep(0.0, 0.05, f) * smoothstep(0.34, 0.05, f);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float prop = iResolution.x / iResolution.y, t = iTime * velocidade;
    float y = uv.y - CHAO;
    vec3 col;
    if (y >= 0.0) {
        col = cidade(uv) + brilho(uv, 0.0) * 0.55 + brilho(uv, 1.0) * (0.35 + 0.45 * neblina);
    } else {
        // Chão molhado: reflexo esticado na vertical, com poças
        float fundo = -y / CHAO, perto = 1.0 / (0.10 + fundo);
        vec2 q = vec2((uv.x - 0.5) * prop * perto, perto * 2.2);
        float poca = smoothstep(0.34, 0.62, 0.65 * noise(q * vec2(1.6, 3.0)) + 0.35 * noise(q * vec2(4.3, 8.0) + 3.0));
        float onda = noise(q * vec2(9.0, 22.0) + vec2(0.0, t * 1.4)) - 0.5;
        float aspero = mix(0.085, 0.020, poca);
        vec3 soma = vec3(0.0);
        for (int i = 0; i < 10; i++) {
            float k = (float(i) + hash(fragCoord + float(i) * 3.1)) / 10.0 - 0.35;
            float dx = (hash(fragCoord.yx + float(i)) - 0.5) * 0.010 * (1.0 - poca) + onda * 0.0045 * (0.3 + fundo);
            soma += min(cidade(vec2(uv.x + dx, CHAO + abs(-y * 1.55 + k * aspero * (0.6 + 2.4 * fundo) + onda * 0.012 * fundo))), vec3(2.2));
        }
        col = soma / 10.0 * mix(0.55, 1.05, poca) * mix(vec3(1.0), vec3(0.80, 0.88, 1.05), 0.6);
        // Respingos
        if (chuva > 0.0) {
            vec2 g = q * vec2(7.0, 9.0), id = floor(g);
            float h = hash(id), f = fract(t * 1.3 + h * 7.0);
            float d = length((fract(g) - 0.5) * vec2(1.0, 1.5));
            col += col * smoothstep(0.05, 0.0, abs(d - f * 0.42)) * (1.0 - f) * step(1.0 - 0.45 * chuva, h) * 1.6;
        }
        // Luz do neon espalhada no asfalto
        col += brilho(vec2(uv.x, CHAO - y * 1.3), 1.0) * mix(0.55, 0.30, poca);
        col *= 1.0 - 0.45 * fundo * fundo;
        col += cidade(vec2(uv.x, CHAO + 0.004)) * 0.35 * exp(-fundo * 22.0);
    }
    if (chuva > 0.0) {
        vec2 p = vec2(uv.x * prop, uv.y);
        float c = gotas(p, 95.0, 2.1, t) * 0.55 + gotas(p + 5.0, 52.0, 1.9, t) * 0.45 + gotas(p + 9.0, 24.0, 1.7, t) * 0.22;
        vec3 ar = brilho(vec2(uv.x, max(uv.y, CHAO + 0.05)), 1.0);
        col += c * chuva * (vec3(0.030, 0.036, 0.055) + ar * 0.9);
    }
    col = 1.0 - exp(-col * 1.7);
    col = mix(col, col * col * (3.0 - 2.0 * col), 0.45); // mais contraste
    vec2 v = uv - 0.5;
    col *= 1.0 - dot(v, v) * 0.55;
    col += (hash(fragCoord + fract(iTime)) - 0.5) / 255.0; // evita faixas no degradê
    fragColor = vec4(col, 1.0);
}
