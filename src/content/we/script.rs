//! Executa os scripts de cena (JavaScript) num ambiente isolado, sem acesso a arquivos ou rede.

use anyhow::{anyhow, Result};
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub struct Scripts {
    ctx: Context,
    _rt: Runtime,
    start: Instant,
    /// Prazo em ms desde `start`: um laço infinito não pode travar o papel de parede
    deadline: Arc<AtomicU64>,
    strikes: u32,
    pub count: usize,
}

pub struct Script<'a> {
    pub key: String,
    pub layer: i64,
    pub source: &'a str,
    pub properties: Value,
    pub value: Value,
}

impl Scripts {
    pub fn new(setup: &Value) -> Result<Self> {
        let rt = Runtime::new()?;
        rt.set_memory_limit(64 << 20);
        rt.set_max_stack_size(512 << 10);
        let start = Instant::now();
        let deadline = Arc::new(AtomicU64::new(u64::MAX));
        let d = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            start.elapsed().as_millis() as u64 > d.load(Ordering::Relaxed)
        })));
        let ctx = Context::full(&rt)?;
        let s = Self { ctx, _rt: rt, start, deadline, strikes: 0, count: 0 };
        s.ctx.with(|c| c.eval::<(), _>(include_str!("runtime.js")).catch(&c).map_err(|e| anyhow!("{e}")))?;
        s.call("__setup", setup, 500)?;
        Ok(s)
    }

    fn call(&self, f: &str, arg: &Value, ms: u64) -> Result<Option<String>> {
        self.deadline.store((self.start.elapsed() + Duration::from_millis(ms)).as_millis() as u64, Ordering::Relaxed);
        self.ctx.with(|c| {
            let f: Function = c.globals().get(f)?;
            f.call((arg.to_string(),)).catch(&c).map_err(|e| anyhow!("{e}"))
        })
    }

    pub fn add(&mut self, s: Script) -> Result<()> {
        self.call(
            "__add",
            &json!({"key": s.key, "layer": s.layer, "source": s.source, "properties": s.properties, "value": s.value}),
            250,
        )?;
        self.count += 1;
        Ok(())
    }

    /// Roda um quadro e devolve as propriedades que mudaram e os comandos dados à cena.
    pub fn frame(&mut self, input: &Value) -> (HashMap<String, Value>, Vec<Value>) {
        if self.strikes > 5 {
            return Default::default();
        }
        let r = self.call("__frame", input, 100).and_then(|s| Ok(serde_json::from_str::<Value>(&s.unwrap_or_default())?));
        match r {
            Ok(mut v) => {
                for e in v["errors"].as_array().into_iter().flatten() {
                    log::debug!("script {}", e.as_str().unwrap_or(""));
                }
                let changes = serde_json::from_value(v["changes"].take()).unwrap_or_default();
                (changes, serde_json::from_value(v["commands"].take()).unwrap_or_default())
            }
            Err(e) => {
                self.strikes += 1;
                log::warn!("scripts da cena: {e:#}");
                Default::default()
            }
        }
    }

    pub fn set_props(&self, props: &Value) {
        if let Err(e) = self.call("__props", props, 250) {
            log::warn!("scripts da cena: {e:#}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Scripts {
        Scripts::new(&json!({"props": {}, "canvas": [100, 50], "effects": [],
            "layers": [{"id": 7, "name": "a", "parent": 0, "origin": "1 2 3", "text": "x", "visible": true}]}))
        .unwrap()
    }
    fn frame() -> Value {
        json!({"dt": 0.1, "time": 1.0, "day": 0.5, "mouse": [0, 0], "down": false, "over": []})
    }

    #[test]
    fn update_changes_values() {
        let mut s = engine();
        let add = |s: &mut Scripts, key: &str, src: &str, value: Value| {
            s.add(Script { key: key.into(), layer: 7, source: src, properties: json!({"d": "-"}), value }).unwrap()
        };
        add(
            &mut s,
            "o7.text",
            "export var scriptProperties = createScriptProperties().addText({name:'d',value:':'}).finish();\nexport function update(v) { return 'a' + scriptProperties.d; }",
            json!("x"),
        );
        add(
            &mut s,
            "o7.origin",
            "import * as WEMath from 'WEMath';\nexport function update(v) { v.x += WEMath.mix(0, 10, engine.frametime); return v; }",
            json!("1 2 3"),
        );
        let (c, _) = s.frame(&frame());
        assert_eq!(c["o7.text"], "a-");
        assert_eq!(c["o7.origin"], json!([2, 2, 3]));
    }

    #[test]
    fn scripts_create_layers_and_control_animations() {
        let mut s = engine();
        let src = "var bars = [];\nexport function init() { for (let i = 0; i < 3; i++) bars.push(thisScene.createLayer('models/bar.json')); thisLayer.getTextureAnimation().stop(); }\nexport function update() { bars.forEach((b, i) => { b.origin = new Vec3(i, 0, 0); }); return thisScene.getLayerCount() + ''; }";
        s.add(Script { key: "o7.text".into(), layer: 7, source: src, properties: json!({}), value: json!("") }).unwrap();
        let (c, cmds) = s.frame(&frame());
        assert_eq!(cmds.iter().filter(|c| c["create"]["image"] == "models/bar.json").count(), 3);
        assert!(cmds.iter().any(|c| c["anim"] == "t7" && c["playing"] == false));
        assert_eq!(c["o7.text"], "4");
        assert_eq!(c["o10000002.origin"], json!([2, 0, 0]));
    }

    #[test]
    fn infinite_loop_is_interrupted() {
        let mut s = engine();
        let src = "export function update() { while (true) {} }";
        s.add(Script { key: "o7.text".into(), layer: 7, source: src, properties: json!({}), value: json!("") }).unwrap();
        let t = Instant::now();
        s.frame(&frame());
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
