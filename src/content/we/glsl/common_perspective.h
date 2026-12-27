// Homografia que leva o quadrado unitário aos quatro pontos dados
mat3 squareToQuad(vec2 p0, vec2 p1, vec2 p2, vec2 p3) {
    vec2 a = p1 - p2, b = p3 - p2, s = p0 - p1 + p2 - p3;
    float d = a.x * b.y - b.x * a.y;
    float g = (s.x * b.y - b.x * s.y) / d, h = (a.x * s.y - s.x * a.y) / d;
    return mat3(p1.x - p0.x + g * p1.x, p1.y - p0.y + g * p1.y, g,
                p3.x - p0.x + h * p3.x, p3.y - p0.y + h * p3.y, h, p0.x, p0.y, 1.0);
}
