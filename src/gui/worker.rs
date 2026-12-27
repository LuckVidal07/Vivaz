//! Envia pedidos ao daemon fora da thread da interface.

use crate::ipc::{self, Request, Status};
use anyhow::Result;
use eframe::egui;
use std::{
    sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

pub struct Worker {
    tx: Sender<Request>,
    rx: Receiver<Result<Status>>,
}

impl Worker {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, jobs) = channel::<Request>();
        let (out, rx) = channel();
        std::thread::spawn(move || {
            let report = |r: Result<Status>| {
                let ok = out.send(r).is_ok();
                ctx.request_repaint();
                ok
            };
            if let Err(e) = ipc::ensure_daemon() {
                report(Err(e));
            }
            loop {
                let mut batch = match jobs.recv_timeout(Duration::from_secs(1)) {
                    Ok(r) => vec![r],
                    // Atualização periódica; silenciosa se o daemon estiver parado.
                    Err(RecvTimeoutError::Timeout) => {
                        if let Ok(s) = ipc::send(&Request::Status) {
                            if !report(Ok(s)) {
                                return;
                            }
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                batch.extend(jobs.try_iter());
                for r in coalesce(batch) {
                    if !report(ipc::ensure_daemon().and_then(|_| ipc::send(&r))) {
                        return;
                    }
                }
            }
        });
        Self { tx, rx }
    }

    pub fn send(&self, r: Request) {
        let _ = self.tx.send(r);
    }

    pub fn poll(&self) -> Option<Result<Status>> {
        self.rx.try_recv().ok()
    }
}

/// Ao arrastar um controle, só o valor mais recente interessa.
fn coalesce(batch: Vec<Request>) -> Vec<Request> {
    let same = |a: &Request, b: &Request| match (a, b) {
        (Request::Property { path: p, key: k, .. }, Request::Property { path: q, key: j, .. }) => p == q && k == j,
        (Request::Settings { .. }, Request::Settings { .. }) => true,
        (Request::Playlist { .. }, Request::Playlist { .. }) => true,
        (Request::Set { output: a, .. }, Request::Set { output: b, .. }) => a == b,
        _ => false,
    };
    let mut out: Vec<Request> = Vec::new();
    for r in batch {
        out.retain(|o| !same(o, &r));
        out.push(r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::PropValue;

    #[test]
    fn keeps_latest_value_per_key() {
        let p = |k: &str, v: f64| Request::Property {
            path: "/a".into(),
            key: k.into(),
            value: Some(PropValue::Number(v)),
        };
        let r = coalesce(vec![p("x", 1.0), p("y", 1.0), p("x", 2.0), Request::Next, Request::Next]);
        assert_eq!(r.len(), 4);
        assert!(matches!(&r[1], Request::Property { value: Some(PropValue::Number(n)), .. } if *n == 2.0));
    }
}
