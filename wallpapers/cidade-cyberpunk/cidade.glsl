// A cidade acima da linha do chão, em camadas do fundo para a frente.
// Abaixo dela, onde nada é desenhado, ficam duas cópias pequenas e borradas: o brilho do neon.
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

float fbm(vec2 p) {
    return 0.5 * noise(p) + 0.25 * noise(p * 2.03 + 3.1) + 0.125 * noise(p * 4.1 + 7.7) + 0.0625 * noise(p * 8.3);
}

const float MINI = 0.2;

// Brilho em volta das luzes fortes, lido do quadro anterior e suavizado no tempo
vec3 brilho(vec2 uv, float raio, vec2 semente) {
    vec3 soma = vec3(0.0);
    vec2 k = vec2(iResolution.y / iResolution.x, 1.0) * raio;
    float giro = hash(semente) * 6.2831;
    for (int i = 0; i < 24; i++) {
        float f = (float(i) + hash(semente + float(i))) / 24.0, a = float(i) * 2.39996 + giro;
        vec2 q = clamp(uv + vec2(cos(a), sin(a)) * f * k, vec2(0.001, CHAO + 0.002), vec2(0.999));
        soma += min(max(texture(iChannel0, q).rgb - 0.22, 0.0), 2.0) * (1.0 - f);
    }
    return soma / 12.0;
}

float px; // tamanho de um pixel, para bordas lisas

float caixa(vec2 p, vec2 meio) {
    vec2 d = abs(p) - meio;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

float cheio(float d) { return smoothstep(px * 0.7, -px * 0.7, d); }

vec3 tinta(float h) {
    if (h < 0.42) return cor_a;
    if (h < 0.80) return cor_b;
    return h < 0.92 ? vec3(1.0, 0.62, 0.18) : vec3(0.62, 0.35, 1.0);
}

// Letra inventada: traços ligados numa grade de 3 por 3 pontos
float letra(vec2 p, float s) {
    p = p * 2.0 + 1.0; // 0 a 2
    if (p.x < -0.3 || p.y < -0.3 || p.x > 2.3 || p.y > 2.3) return 0.0;
    float d = 9.0;
    for (int i = 0; i < 3; i++) {
        float k = float(i);
        if (hash(vec2(s, k)) > 0.28) d = min(d, caixa(p - vec2(1.0, k), vec2(1.0 - 0.5 * step(0.7, hash(vec2(s, k + 9.0))), 0.0)));
        if (hash(vec2(s, k + 4.0)) > 0.45) d = min(d, caixa(p - vec2(k, 1.0 + 0.5 * sign(hash(vec2(s, k + 20.0)) - 0.5)), vec2(0.0, 0.5)));
    }
    return smoothstep(0.24, 0.12, d);
}

// Uma fileira de prédios. rgb = cor; a = cobertura.
vec4 fileira(vec2 p, float larg, float alt, float s, float perto, float t) {
    float id = floor(p.x / larg);
    float x = (fract(p.x / larg) - 0.5) * larg;
    float h1 = hash(vec2(id, s)), h2 = hash(vec2(id, s + 17.0)), h3 = hash(vec2(id, s + 31.0));
    float meia = larg * (0.36 + 0.15 * h2), topo = alt * (0.42 + 0.58 * h1);
    // Corpo, recuo no alto e antena
    float corpo = max(abs(x) - meia, p.y - topo);
    float m2 = meia * (0.45 + 0.35 * h3), t2 = topo + alt * 0.13 * step(0.35, h2);
    corpo = min(corpo, max(abs(x + meia * (h1 - 0.5) * 0.4) - m2, p.y - t2));
    float torre = t2 + alt * 0.16 * h3;
    corpo = min(corpo, max(abs(x) - 0.0012 - 0.0015 * perto, p.y - torre));
    float cobre = cheio(corpo);
    vec3 luz = vec3(0.0);
    vec3 cor = tinta(h3);
    if (cobre > 0.0) {
        luz = mix(vec3(0.012, 0.016, 0.040), vec3(0.030, 0.022, 0.060), h2) * (0.7 + 0.5 * smoothstep(0.0, topo, p.y));
        // Fachada: colunas e andares, com a luz da rua subindo por ela
        luz *= 0.75 + 0.5 * step(0.5, fract(x / (larg * 0.11) + h1)) * step(0.4, h1);
        luz += mix(cor_a, cor_b, h2) * 0.075 * exp(-p.y * 9.0) * neon;
        // Janelas
        vec2 passo = mix(vec2(0.0046, 0.0068), vec2(0.0088, 0.0128), perto) * (0.85 + 0.4 * h2);
        vec2 g = vec2(x + 3.0, p.y) / passo, gi = floor(g), gf = fract(g) - 0.5;
        float hj = hash(gi + id * 13.7 + s);
        float andar = hash(vec2(gi.y, id + s));
        float acesa = step(0.80 - 0.22 * step(0.82, andar) - 0.12 * h1, hj);
        vec2 cj0 = (gi + 0.5) * passo - vec2(3.0, 0.0); // centro da janela: ou aparece inteira, ou não aparece
        float dentro = step(abs(cj0.x), meia - passo.x * 0.9) * step(cj0.y, topo - passo.y * 1.4);
        float nitida = clamp(passo.x / px * 0.25, 0.25, 1.0);
        float forma = mix(0.32, smoothstep(0.36, 0.28, abs(gf.x)) * smoothstep(0.34, 0.24, abs(gf.y)), nitida);
        float pisca = hj > 0.992 ? step(0.35, noise(vec2(t * 5.0, hj * 900.0))) : 1.0;
        vec3 cj = hj > 0.97 ? cor * 1.6 : mix(vec3(1.0, 0.66, 0.34), mix(vec3(0.55, 0.78, 1.0), cor, 0.35), step(0.45, hash(vec2(id, s + 5.0)) * 0.6 + fract(hj * 37.0) * 0.4));
        luz += cj * acesa * dentro * forma * pisca * (0.22 + 0.55 * fract(hj * 91.0));
        // Friso de neon na quina ou no topo
        if (h1 > 0.45) {
            float lado = h2 > 0.5 ? 1.0 : -1.0;
            float f = abs(x - lado * (meia - 0.002 - 0.002 * perto));
            luz += cor * neon * smoothstep(px + 0.0012 * perto, 0.0, f) * step(p.y, topo) * 1.1;
        } else if (h2 > 0.4) {
            luz += cor * neon * smoothstep(px + 0.0014 * perto, 0.0, abs(p.y - topo + 0.004 + 0.003 * perto)) * step(abs(x), meia) * 1.3;
        }
        if (perto > 0.3) {
            float tipo = hash(vec2(id, s + 47.0));
            if (tipo > 0.42) {
                // Letreiro vertical
                float w = min(0.013 + 0.012 * perto, meia * 0.5), n = 4.0 + floor(h1 * 4.0);
                vec2 c = vec2((h2 - 0.5) * (meia - w * 1.5) * 1.6, topo * (0.56 + 0.16 * h3));
                vec2 q = vec2(x, p.y) - c;
                float d = caixa(q, vec2(w, w * n));
                vec3 cl = tinta(hash(vec2(id, s + 53.0)));
                float vivo = tipo > 0.93 ? 0.35 + 0.65 * step(0.3, noise(vec2(t * 9.0, id))) : 1.0;
                luz = mix(luz, vec3(0.012, 0.010, 0.022) + cl * 0.05, cheio(d));
                luz += cl * neon * vivo * smoothstep(px + 0.001, 0.0, abs(d + 0.0022)) * 1.5;
                float lin = floor(q.y / (2.0 * w) + n * 0.5);
                vec2 cel = vec2(q.x / w, (fract(q.y / (2.0 * w) + n * 0.5) - 0.5) * 2.0) / 1.45;
                if (d < 0.0) luz += mix(cl, vec3(1.0), 0.35) * neon * vivo * letra(cel, id * 7.0 + lin * 3.0 + s) * 1.7;
                luz += cl * neon * vivo * 0.16 * exp(-max(d, 0.0) * 34.0);
            } else if (tipo > 0.24 && meia > 0.035) {
                // Telão: barras e linhas que correm
                vec2 c = vec2(0.0, topo * 0.72), q = vec2(x, p.y) - c, m = vec2(meia * 0.74, meia * 0.52);
                float d = caixa(q, m);
                vec2 u = q / m;
                vec3 ca = tinta(fract(h1 * 7.0)), cb = tinta(fract(h2 * 5.0));
                float troca = floor(t * 0.12 + h1 * 9.0), a = hash(vec2(troca, id));
                vec3 tela;
                if (a < 0.4) {
                    float b = floor((u.x + 1.0) * 7.0);
                    float v = noise(vec2(b * 3.1, t * 1.6 + id));
                    tela = mix(ca, cb, b / 13.0) * step((u.y + 1.0) * 0.5, v * 0.95) * step(0.16, fract((u.x + 1.0) * 7.0)) + ca * 0.10;
                } else if (a < 0.7) {
                    float r = length(u * vec2(1.4, 1.0));
                    tela = ca * smoothstep(0.10, 0.0, abs(r - 0.62)) + cb * smoothstep(0.42, 0.36, r) * (0.55 + 0.45 * sin(u.y * 26.0 - t * 4.0)) + cb * 0.08;
                } else {
                    float w = 0.42;
                    float cx = u.x * m.x / m.y + t * 0.35, l = floor(cx / (w * 2.0));
                    vec2 cel = vec2((fract(cx / (w * 2.0)) - 0.5) * 2.0, u.y / w) / 1.45;
                    tela = ca * 0.16 + mix(cb, vec3(1.0), 0.4) * letra(cel, l + id * 5.0);
                }
                tela *= 0.82 + 0.18 * sin(p.y / px * 1.6);
                if (d < 0.0) luz = tela * neon * 0.95;
                luz += mix(ca, cb, 0.5) * neon * 0.13 * exp(-max(d, 0.0) * 26.0);
            }
        }
    }
    // Luz de alerta na antena
    vec2 q = vec2(x, p.y - torre);
    float alerta = smoothstep(0.55, 1.0, sin(t * 1.7 + h1 * 40.0));
    float halo = exp(-dot(q, q) / (2.2e-6 + 6e-6 * perto)) + 0.12 * exp(-length(q) * 240.0);
    luz += vec3(1.0, 0.10, 0.12) * alerta * halo * step(0.3, h3) * 1.8;
    cobre = max(cobre, clamp(halo * alerta * step(0.3, h3), 0.0, 1.0));
    return vec4(luz, cobre);
}

// Carros voadores: pontos de luz com rastro, em faixas
vec3 carros(vec2 p, float y0, float dir, float tam, float s, float t) {
    vec3 soma = vec3(0.0);
    for (int i = 0; i < 2; i++) {
        float k = float(i), sent = i == 0 ? dir : -dir;
        float passo = 0.26, x = p.x * sent - t * (0.045 + 0.022 * k) * (0.6 + tam) + s;
        float id = floor(x / passo), h = hash(vec2(id, s + k * 7.0));
        if (h > trafego) continue;
        float cx = (fract(x / passo) - 0.3 - 0.4 * fract(h * 17.0)) * passo;
        float cy = p.y - y0 - k * 0.022 * tam - 0.010 * (fract(h * 53.0) - 0.5) - 0.003 * sin(t * 0.7 + h * 30.0);
        float r = 0.0016 * tam + px * 0.4;
        vec3 c = i == 0 ? vec3(0.75, 0.92, 1.0) : vec3(1.0, 0.16, 0.14);
        soma += c * exp(-(cx * cx + cy * cy) / (r * r)) * 2.2;
        soma += c * step(cx, 0.0) * exp(cx * 24.0 / tam) * exp(-cy * cy / (r * r * 0.35)) * 0.75;
        soma += c * exp(-length(vec2(cx * 0.6, cy)) * 95.0 / tam) * 0.16;
    }
    return soma;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    if (uv.y < CHAO - 0.004) {
        fragColor = vec4(0.0);
        vec2 c = uv / MINI;
        float qual = floor(c.x / 1.1);
        c.x -= qual * 1.1;
        if (qual < 2.0 && c.x < 1.02 && c.y < 1.02 && iFrame > 0) {
            vec2 alvo = vec2(c.x, CHAO + c.y * (1.0 - CHAO));
            vec3 b = brilho(alvo, qual < 1.0 ? 0.045 : 0.20, fragCoord + fract(iTime * 3.7) * 91.0);
            fragColor = vec4(mix(texelFetch(iChannel0, ivec2(fragCoord), 0).rgb, b, iFrame < 3 ? 1.0 : 0.12), 1.0);
        }
        return;
    }
    float prop = iResolution.x / iResolution.y, t = iTime * velocidade + 30.0;
    px = 1.0 / iResolution.y;
    float m = (iMouse.x / iResolution.x - 0.5) * 0.06;
    vec2 p = vec2((uv.x - 0.5) * prop, uv.y - CHAO);
    float vale = exp(-p.x * p.x * 3.5); // o clarão da avenida, no meio

    // Céu poluído, aceso por baixo
    vec3 quente = mix(cor_a, vec3(1.0, 0.45, 0.25), 0.25), frio = mix(cor_b, vec3(0.15, 0.2, 0.9), 0.55);
    float nuvem = fbm(vec2(p.x * 2.2 + t * 0.012 + m * 0.2, p.y * 5.0 - t * 0.004));
    vec3 col = mix(frio * 0.20, vec3(0.012, 0.012, 0.042), smoothstep(0.1, 0.75, p.y));
    col += quente * 0.52 * exp(-p.y * 4.2) * (0.35 + 0.65 * vale);
    col += mix(frio, quente, vale) * smoothstep(0.32, 0.72, nuvem) * 0.34 * exp(-p.y * 1.5);
    // Lua enorme atrás dos prédios
    vec2 l = p - vec2(0.36 + m * 0.1, 0.47);
    float r = length(l), crat = fbm(l * 9.0 + 4.0);
    vec3 lua = mix(cor_a, vec3(1.0, 0.80, 0.74), 0.62) * (0.42 + 0.55 * crat) * smoothstep(-0.26, 0.18, l.y);
    col = mix(col, col * 0.5 + lua * 0.62, smoothstep(px * 1.5, -px * 1.5, r - 0.185) * (1.0 - 0.55 * smoothstep(0.45, 0.8, nuvem)));
    col += mix(cor_a, vec3(1.0, 0.7, 0.7), 0.3) * 0.10 * exp(-max(r - 0.185, 0.0) * 9.0);
    // Holofotes
    for (int i = 0; i < 3; i++) {
        float k = float(i), a = 0.42 * sin(t * (0.10 + 0.03 * k) + k * 2.1) + (k - 1.0) * 0.25;
        vec2 q = p - vec2((k - 1.0) * 0.55 - 0.1, 0.05);
        float d = abs(q.x * cos(a) - q.y * sin(a)), y = max(q.x * sin(a) + q.y * cos(a), 0.0);
        col += mix(frio, cor_b, 0.4) * 0.20 * smoothstep(0.004 + y * 0.055, 0.0, d) * exp(-y * 2.2);
    }

    // Camadas, com neblina entre elas
    for (int i = 0; i < 5; i++) {
        float k = float(i) / 4.0;
        // Mais baixas no meio, para abrir a avenida
        float alt = mix(0.30, 0.62, k * k * 0.6 + k * 0.4) * (i == 1 ? 1.25 : 1.0);
        float larg = mix(0.055, 0.21, k * k * 0.5 + k * 0.5);
        vec2 q = vec2(p.x + m * (0.15 + k) + 7.3 * float(i + 1), p.y);
        // A altura muda por prédio, não por pixel
        float centro = (floor(q.x / larg) + 0.5) * larg - 7.3 * float(i + 1); // sem o mouse, senão o prédio cresceria com ele
        float abre = mix(1.0, 0.26, exp(-centro * centro * mix(26.0, 6.0, k)) * smoothstep(0.1, 0.6, k));
        vec4 b = fileira(q, larg, alt * abre, float(i) * 5.0 + 2.0, k, t);
        vec3 bruma = mix(frio * 0.30, quente * 0.62, vale * 0.8 + 0.1) * mix(1.0, 0.35, k);
        float fog = clamp(neblina * (1.0 - k * 0.86) * (0.22 + 0.85 * exp(-p.y * 5.0)), 0.0, 0.94);
        col = mix(col, mix(b.rgb, bruma, fog), b.a);
        if (i == 1) col += carros(p, 0.40, 1.0, 0.55, 3.0, t) * 0.8;
        if (i == 2) col += carros(p, 0.29, -1.0, 0.85, 8.0, t);
        if (i == 3) col += carros(p, 0.185, 1.0, 1.4, 21.0, t);
        col += bruma * neblina * 0.22 * (1.05 - k) * exp(-p.y * 12.0) * (0.6 + 0.8 * noise(vec2(p.x * 4.0 - t * 0.05, p.y * 9.0 + k * 9.0)));
    }
    fragColor = vec4(max(col, 0.0), 1.0);
}
