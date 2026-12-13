//! Pré-escuta do browser (como no VirtualDJ): ouvir a música selecionada no fone antes de
//! carregar num deck. Não usa deck nenhum e não sai no master.
//!
//! Uma thread lê a música aos poucos (`track::Leitor`, sem abrir o arquivo inteiro na memória),
//! converte para a taxa do motor e enche uma fila de ~1 s; o motor (`Cmd::PreviewAttach`) toca
//! essa fila só no fone. Parar, trocar de música ou a música acabar soltam a fila.

use crate::shared::{Cmd, CmdTx};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

struct Tocando {
    path: PathBuf,
    viva: Arc<AtomicBool>,
    /// Segundo da música que está saindo no fone agora (f64 em bits).
    pos: Arc<AtomicU64>,
    dur_s: Arc<AtomicU64>,
}

static ATUAL: Mutex<Option<Tocando>> = Mutex::new(None);

/// Segundos do começo em que a pré-escuta começa (pula a introdução, mas ainda é o começo).
pub const COMECO_S: f64 = 12.0;

/// De onde a pré-escuta começa.
#[derive(Clone, Copy, Debug)]
pub enum Inicio {
    /// Segundos do começo (música mais curta que o dobro disso: do zero).
    Segundos(f64),
    /// Parte da música (0 a 1): o toque na waveform.
    Fracao(f64),
}

/// Toca `path` no fone a partir de `inicio`. Se já estava tocando outra, troca.
pub fn tocar(cmd: &CmdTx, path: &Path, inicio: Inicio, fs: f64) {
    parar(cmd);
    let fs = if fs > 1000.0 { fs } else { 48_000.0 };
    let cap = fs as usize; // ~1 s de folga
    let (mut tx, rx) = rtrb::RingBuffer::<[f32; 2]>::new(cap);
    let viva = Arc::new(AtomicBool::new(true));
    let pos = Arc::new(AtomicU64::new(0f64.to_bits()));
    let dur_s = Arc::new(AtomicU64::new(0f64.to_bits()));
    *ATUAL.lock() = Some(Tocando { path: path.to_path_buf(), viva: viva.clone(), pos: pos.clone(), dur_s: dur_s.clone() });
    cmd.send(Cmd::PreviewAttach(rx));
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new().name("pre-escuta".into()).spawn(move || {
        // Duração: a do arquivo, ou a da análise guardada (nem todo MP3 diz quanto tem).
        let guardada = crate::store::load(&path).map(|s| s.low.len() as f64 / crate::track::BINS_PER_SEC);
        let dur = match crate::track::Leitor::abrir(&path, 0.0) {
            Ok(l) => l.dur_s.or(guardada),
            Err(_) => guardada,
        };
        let inicio_s = match (inicio, dur) {
            (Inicio::Segundos(s), Some(d)) if d < s * 2.0 => 0.0,
            (Inicio::Segundos(s), _) => s.max(0.0),
            (Inicio::Fracao(f), Some(d)) => (f.clamp(0.0, 0.98) * d).max(0.0),
            (Inicio::Fracao(f), None) => f.clamp(0.0, 1.0) * 240.0,
        };
        dur_s.store(dur.unwrap_or(0.0).to_bits(), Relaxed);
        let mut leitor = match crate::track::Leitor::abrir(&path, inicio_s) {
            Ok(l) => l,
            Err(e) => {
                log::warn!("pré-escuta: {e}");
                viva.store(false, Relaxed);
                return;
            }
        };
        // Converte da taxa do arquivo para a do motor (linear: é só para ouvir no fone).
        let passo = leitor.sr / fs;
        let mut t = 0.0f64;
        let mut ant = [0.0f32; 2];
        let mut enviados = 0u64;
        let mut fila: Vec<[f32; 2]> = Vec::with_capacity(4096);
        loop {
            if !viva.load(Relaxed) || tx.is_abandoned() {
                return;
            }
            fila.clear();
            let continua = leitor.ler(&mut |l, r| {
                // Quadros do arquivo → quadros do motor entre o anterior e este.
                while t < 1.0 {
                    let k = t as f32;
                    fila.push([ant[0] + (l - ant[0]) * k, ant[1] + (r - ant[1]) * k]);
                    t += passo;
                }
                t -= 1.0;
                ant = [l, r];
            });
            for f in &fila {
                while tx.push(*f).is_err() {
                    if !viva.load(Relaxed) || tx.is_abandoned() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                enviados += 1;
            }
            let na_fila = (cap - tx.slots()) as f64;
            pos.store((inicio_s + (enviados as f64 - na_fila) / fs).to_bits(), Relaxed);
            if !matches!(continua, Ok(true)) {
                break;
            }
        }
        // Acabou a música: espera o fone tocar o que sobrou e para sozinha.
        while viva.load(Relaxed) && !tx.is_abandoned() && tx.slots() < cap {
            let na_fila = (cap - tx.slots()) as f64;
            pos.store((inicio_s + (enviados as f64 - na_fila) / fs).to_bits(), Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        viva.store(false, Relaxed);
    });
}

/// Para a pré-escuta (se estiver tocando).
pub fn parar(cmd: &CmdTx) {
    if let Some(t) = ATUAL.lock().take() {
        t.viva.store(false, Relaxed);
        cmd.send(Cmd::PreviewDetach);
    }
}

/// O que está na pré-escuta: música, segundo atual e duração (0 = não sabe). `None`: parada.
/// A música que acabou sozinha também conta como parada (e solta a fila do motor).
pub fn estado(cmd: &CmdTx) -> Option<(PathBuf, f64, f64)> {
    let mut a = ATUAL.lock();
    let t = a.as_ref()?;
    if !t.viva.load(Relaxed) {
        a.take();
        cmd.send(Cmd::PreviewDetach);
        return None;
    }
    Some((t.path.clone(), f64::from_bits(t.pos.load(Relaxed)), f64::from_bits(t.dur_s.load(Relaxed))))
}

#[cfg(test)]
mod tests {
    /// WAV 16 bits estéreo de `segundos` (seno de 440 Hz).
    fn wav(path: &std::path::Path, sr: u32, segundos: f64) {
        let n = (sr as f64 * segundos) as u32;
        let mut b = Vec::new();
        let dados = n * 4;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + dados).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&dados.to_le_bytes());
        for i in 0..n {
            let v = ((i as f64 * 440.0 * std::f64::consts::TAU / sr as f64).sin() * 12000.0) as i16;
            b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn le_aos_poucos_a_partir_do_ponto() {
        let f = std::env::temp_dir().join(format!("djos-preescuta-{}.wav", std::process::id()));
        wav(&f, 44100, 3.0);
        let mut l = crate::track::Leitor::abrir(&f, 1.0).unwrap();
        assert_eq!(l.sr, 44100.0);
        assert!(l.dur_s.is_some_and(|d| (d - 3.0).abs() < 0.01));
        let mut n = 0usize;
        let mut pico = 0f32;
        while l.ler(&mut |a, _| {
            n += 1;
            pico = pico.max(a.abs());
        })
        .unwrap()
        {}
        let s = n as f64 / 44100.0;
        assert!((s - 2.0).abs() < 0.1, "pulou 1 s de 3: sobram ~2 s ({s:.2} s)");
        assert!(pico > 0.3, "tem som ({pico})");
        let _ = std::fs::remove_file(&f);
    }
}
