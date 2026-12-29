// Luz da aurora, em perspectiva: cortinas verticais vistas de baixo, somadas em fatias de altitude.
// Ocupa só o canto inferior esquerdo do buffer (um nono dos pixels) e mistura com o quadro anterior.
const float ESCALA = 1.0 / 3.0;
const int FATIAS = 30;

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

// Densidade das cortinas no plano horizontal: x para o lado, y para longe.
vec2 cortinas(vec2 p, float t) {
    // Dobras: o que forma os ganchos brilhantes quando vistas quase de lado
    p += 0.60 * vec2(sin(p.y * 0.9 + t * 0.11), sin(p.x * 0.8 - t * 0.08));
    p += 0.34 * vec2(sin(p.y * 2.3 - t * 0.17 + 1.3), sin(p.x * 2.1 + t * 0.14));
    float soma = 0.0, fio = 0.0;
    for (int i = 0; i < 4; i++) {
        float k = float(i);
        float linha = 1.5 + k * 1.35 + 0.5 * sin(p.x * (0.7 + k * 0.15) + k * 2.4 + t * 0.05) - p.x * 0.42;
        float d = p.y - linha;
        // Nítida de um lado, dissolvida do outro
        float c = d > 0.0 ? exp(-d * 1.7) : exp(d * 7.0);
        float trecho = 0.18 + smoothstep(0.25, 0.72, noise(vec2(p.x * 0.6 + k * 5.7 - t * 0.03, k * 3.1 + t * 0.02)));
        float x = p.x * 5.0 + k * 11.0;
        float raio = noise(vec2(x, t * 0.12 + k)) * 0.6 + noise(vec2(x * 3.1, t * 0.2 + k)) * 0.4;
        soma += c * trecho;
        fio += c * trecho * raio * raio * 2.6;
    }
    return vec2(soma, fio);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 area = floor(iResolution.xy * ESCALA);
    if (fragCoord.x > area.x + 2.0 || fragCoord.y > area.y + 2.0) {
        fragColor = vec4(0.0);
        return;
    }
    vec2 uv = fragCoord / area; // x: largura; y: do horizonte ao alto do céu
    float t = iTime * velocidade + 40.0;
    vec3 dir = normalize(vec3((uv.x - 0.5) * 1.9, 0.10 + uv.y * 0.95, 1.0));
    float ruido = hash(fragCoord + fract(iTime * 7.0) * 61.0);
    vec3 col = vec3(0.0);
    for (int i = 0; i < FATIAS; i++) {
        float a = (float(i) + ruido) / float(FATIAS);
        float h = 1.0 + a * a * 3.2;
        vec2 p = dir.xz / dir.y * h;
        // Os raios seguem o campo magnético, um pouco inclinado
        p.x -= (h - 1.0) * 0.28;
        if (p.y > 11.0) continue;
        vec2 c = cortinas(p, t);
        float luz = mix(c.x * 0.55, c.y, clamp(raios, 0.0, 1.5));
        float perfil = smoothstep(0.0, 0.06, a) * (exp(-a * 5.0) + 0.16 * exp(-a * 1.2));
        vec3 tom = mix(cor_base * vec3(1.7, 1.05, 0.35), cor_base * vec3(0.45, 0.95, 1.25), smoothstep(0.03, 0.26, a));
        tom = mix(tom, cor_topo * 1.25, smoothstep(0.28, 0.72, a));
        col += tom * luz * perfil * (0.35 + a) * exp(-p.y * 0.05);
    }
    // Mais forte do centro para a direita; a esquerda fica para as estrelas
    col *= 16.0 / float(FATIAS) * mix(0.10, 1.0, smoothstep(0.02, 0.48, uv.x + uv.y * 0.12));
    // Clarão difuso perto do horizonte
    float meio = exp(-pow((uv.x - 0.62) * 2.3, 2.0));
    col += cor_base * vec3(0.95, 1.0, 0.35) * 0.22 * meio * exp(-uv.y * 5.5);
    col += cor_base * vec3(0.25, 0.75, 1.1) * 0.10 * smoothstep(0.1, 0.9, uv.x) * exp(-uv.y * 1.6);
    // Segura os trechos fortes, para a cor não virar branco
    col /= 1.0 + 0.55 * dot(col, vec3(0.3, 0.6, 0.1));
    vec3 antes = texelFetch(iChannel0, ivec2(fragCoord), 0).rgb;
    fragColor = vec4(iFrame < 2 ? col : mix(antes, col, 0.18), 1.0);
}
