const float ESCALA = 1.0 / 3.0;
const float HORIZONTE = 0.255;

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
    return 0.5 * noise(p) + 0.25 * noise(p * 2.03 + 3.1) + 0.125 * noise(p * 4.1 + 7.7) + 0.0625 * noise(p * 8.3 + 1.9);
}

vec3 aurora(vec2 c) {
    vec2 area = floor(iResolution.xy * ESCALA);
    vec2 px = clamp(c, vec2(0.002), vec2(0.998)) * area;
    return texture(iChannel0, clamp(px, vec2(1.0), area - 1.0) / iResolution.xy).rgb * intensidade;
}

float monte(float x, float centro, float altura, float esq, float dir) {
    float d = x - centro;
    return altura * exp(-pow(abs(d) / (d < 0.0 ? esq : dir), 1.35));
}

// Contorno das montanhas acima da água, em frações da altura da tela
float serra(float x) {
    float m = monte(x, 0.335, 0.058, 0.055, 0.045);
    m = max(m, monte(x, 0.475, 0.079, 0.085, 0.10));
    m = max(m, monte(x, 0.655, 0.115, 0.15, 0.2));
    m = max(m, monte(x, 0.845, 0.168, 0.21, 0.75));
    m = max(m, monte(x, 1.03, 0.176, 0.24, 0.3));
    float detalhe = (fbm(vec2(x * 24.0, 2.0)) - 0.47) * 0.024 + (noise(vec2(x * 260.0, 5.0)) - 0.5) * 0.0035;
    return m + detalhe * smoothstep(0.0, 0.06, m) - 0.012 * smoothstep(0.24, 0.17, x);
}

// Morros distantes, à esquerda
float longe(float x) {
    return 0.017 + 0.022 * fbm(vec2(x * 13.0 + 1.0, 8.0)) - 0.05 * smoothstep(0.08, 0.27, x);
}

vec3 estrelas(vec2 p, float grade, float chance) {
    vec2 g = p * grade, id = floor(g);
    float h = hash(id);
    if (h < chance) return vec3(0.0);
    vec2 pos = 0.25 + 0.5 * vec2(hash(id + 7.1), hash(id + 3.3));
    float d = length(fract(g) - pos) / grade * iResolution.y;
    float brilho = pow(hash(id + 11.7), 5.0) * 1.6 + 0.16;
    float pisca = 0.8 + 0.2 * sin(iTime * (0.8 + h * 2.0) + hash(id + 5.0) * 40.0);
    float r = 0.0006 * iResolution.y * (1.0 + brilho);
    float luz = exp(-d * d / (r * r)) + 0.05 * brilho * exp(-d / (r * 3.0));
    return mix(vec3(0.65, 0.8, 1.0), vec3(1.0, 0.92, 0.85), hash(id + 2.2)) * luz * brilho * pisca;
}

vec3 cadente(vec2 p) {
    float ciclo = floor(iTime / 11.0), t = fract(iTime / 11.0) * 11.0;
    float a = hash(vec2(ciclo, 3.7)), b = hash(vec2(ciclo, 9.1));
    if (t > 0.9) return vec3(0.0);
    vec2 rumo = normalize(vec2(a > 0.5 ? 1.0 : -1.0, -0.35 - 0.4 * b));
    vec2 d = p - (vec2(0.35 + a * 1.1, 0.72 + 0.22 * b) + rumo * t * 0.55);
    float atras = -dot(d, rumo), lado = abs(dot(d, vec2(-rumo.y, rumo.x)));
    float rastro = step(0.0, atras) * exp(-atras * 13.0) * exp(-pow(lado * iResolution.y / 1.3, 2.0));
    return vec3(0.8, 0.95, 1.0) * rastro * sin(t / 0.9 * 3.14159);
}

// `c`: x de 0 a 1 na largura; y de 0 no horizonte a 1 no alto
vec3 ceu(vec2 c) {
    vec3 col = mix(vec3(0.020, 0.075, 0.085), vec3(0.012, 0.020, 0.058), smoothstep(0.0, 0.75, c.y));
    col += vec3(0.018, 0.012, 0.045) * smoothstep(0.75, 0.2, abs(c.x - 0.35)) * c.y;
    return col;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float prop = iResolution.x / iResolution.y;
    vec2 mouse = iMouse.xy / iResolution.xy - 0.5;
    float xMonte = uv.x + mouse.x * 0.012, xCeu = uv.x + mouse.x * 0.004;
    float y = uv.y - HORIZONTE;
    vec3 col;
    if (y >= 0.0) {
        vec2 c = vec2(xCeu, y / (1.0 - HORIZONTE));
        vec3 luz = aurora(c);
        col = ceu(c) + luz;
        vec2 p = vec2(xCeu * prop, uv.y);
        // A aurora ofusca as estrelas mais fracas
        float some = smoothstep(0.03, 0.3, c.y) / (1.0 + dot(luz, vec3(3.0)));
        col += (estrelas(p, 24.0, 0.86) + estrelas(p + 3.0, 60.0, 0.80) * 0.6) * some;
        if (estrelas_cadentes) col += cadente(p);
        // Névoa baixa sobre a água
        col += (vec3(0.05, 0.085, 0.10) + aurora(vec2(xCeu, 0.12)) * 0.10) * exp(-y * 70.0) * smoothstep(0.5, 0.1, uv.x);
        float borda = 1.2 / iResolution.y;
        float l = longe(xMonte);
        col = mix(col, vec3(0.006, 0.017, 0.028) + luz * 0.03, smoothstep(borda, -borda, y - l));
        float m = serra(xMonte);
        vec3 pedra = vec3(0.0025, 0.004, 0.006) + luz * 0.012 * smoothstep(m - 0.03, m, y);
        col = mix(col, pedra, smoothstep(borda, -borda, y - m));
    } else {
        float fundo = -y / HORIZONTE; // 0 no horizonte, 1 embaixo
        float t = iTime * 0.6;
        // Ondas alongadas, maiores perto de quem olha
        float perto = 1.0 / (0.06 + fundo);
        vec2 o = vec2(uv.x * prop * 3.2 * perto * 0.5, perto * 6.0);
        float onda = noise(o + vec2(t * 0.25, t * 0.9)) + 0.5 * noise(o * 2.3 + vec2(-t * 0.4, t * 1.3)) - 0.75;
        float fino = noise(vec2(uv.x * prop * 60.0 * perto * 0.3, perto * 38.0 + t * 2.6)) - 0.5;
        vec2 desvio = (vec2(0.006, 0.030) * onda + vec2(0.0015, 0.008) * fino) * ondas * (0.15 + fundo);
        float alto = -y * 1.0;
        vec3 soma = vec3(0.0);
        // Reflexo borrado na vertical, como o de uma água quase parada
        for (int i = 0; i < 6; i++) {
            float k = (float(i) + hash(fragCoord + float(i))) / 6.0 - 0.5;
            vec2 q = vec2(uv.x + desvio.x, max(alto + desvio.y + k * (0.012 + 0.05 * fundo), 0.0005));
            vec2 c = vec2(q.x + mouse.x * 0.004, q.y * 1.9 / (1.0 - HORIZONTE));
            float xr = q.x + mouse.x * 0.012;
            float m = max(serra(xr) * 1.02, longe(xr));
            float livre = smoothstep(-0.004, 0.006 + 0.02 * fundo, q.y - m);
            soma += mix(vec3(0.002, 0.004, 0.006), ceu(c) + aurora(c) * 0.85, livre);
        }
        col = soma / 6.0 * vec3(0.62, 0.74, 0.70) * (1.0 - 0.55 * fundo * fundo);
        col += (vec3(0.03, 0.05, 0.06)) * exp(-fundo * 26.0) * smoothstep(0.45, 0.05, uv.x);
    }
    col = 1.0 - exp(-col * 1.85);
    col = mix(col, col * col * (3.0 - 2.0 * col), 0.4); // mais contraste
    col = mix(vec3(dot(col, vec3(0.3, 0.6, 0.1))), col, 1.12);
    vec2 v = uv - 0.5;
    col *= 1.0 - dot(v, v) * 0.45;
    col = max(col, 0.0) + (hash(fragCoord + fract(iTime)) - 0.5) / 255.0; // evita faixas no degradê
    fragColor = vec4(col, 1.0);
}
