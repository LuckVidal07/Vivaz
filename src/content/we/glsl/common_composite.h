uniform float g_CompositeAlpha; // {"material":"compositealpha","default":1}
uniform vec3 g_CompositeColor; // {"material":"compositecolor","default":"1 1 1"}
uniform vec2 g_CompositeOffset; // {"material":"compositeoffset","default":"0 0"}
vec2 ApplyCompositeOffset(vec2 uv, vec2 res) {
#if COMPOSITE != 0
    return uv + g_CompositeOffset / res;
#else
    return uv;
#endif
}
vec4 ApplyComposite(vec4 base, vec4 fx) {
    float o = clamp(g_CompositeAlpha, 0.0, 1.0);
#if COMPOSITEMONO == 1
    fx.rgb = vec3(greyscale(fx.rgb));
#endif
    fx.rgb *= g_CompositeColor;
#if COMPOSITE == 1
    fx = vec4(ApplyBlending(BLENDMODE, base.rgb, fx.rgb, fx.a * g_CompositeAlpha), max(fx.a * o, base.a));
#endif
#if COMPOSITE == 2
    fx.a *= o;
    fx = mix(fx, base, base.a);
#endif
#if COMPOSITE == 3
    fx.a *= o * (1.0 - base.a);
#endif
    return fx;
}
