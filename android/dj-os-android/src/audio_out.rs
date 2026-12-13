//! Saída de som da versão Android: um motor só, a 48 kHz, tocando por onde der.
//!
//! - **REV1 ligada** (`usb.rs`): som direto pela USB dela, 4 canais (1-2 master, 3-4 fone). O
//!   Android da central não toca em placa USB (o HAL de áudio USB está desligado no firmware).
//! - **Sem a REV1**: saída da central pelo AAudio (2 canais, sem fone), para ver e ouvir sem a
//!   controladora.
//! - **No PC** (`src/pc.rs`): o motor roda no ritmo do relógio, sem som (só para desenhar telas).
//!
//! O motor fica em `MOTOR`; quem toca pega o lock a cada bloco. `USB_ATIVO` diz que a REV1 está
//! tocando: aí a saída da central manda silêncio sem rodar o motor (ele não pode andar duas vezes).
//! Ligar ou desligar a REV1 com o app aberto troca a saída sem perder as músicas dos decks.
use crate::engine::Engine;
use crate::shared::{Cmd, SharedSnap};
use crate::track::Track;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

/// Taxa do motor: a da REV1 (ela só tem 48 kHz).
pub const FS: u32 = 48_000;

pub static MOTOR: Mutex<Option<Engine>> = parking_lot::const_mutex(None);
pub static USB_ATIVO: AtomicBool = AtomicBool::new(false);
/// Para onde o som está indo (aparece na barra de cima e em CONFIG → ÁUDIO).
pub static STATUS: Mutex<String> = parking_lot::const_mutex(String::new());

/// Carga do motor (para o registro e a tela): tempo gasto e tempo de som, em ns; pior bloco em
/// milésimos do tempo dele; blocos que atrasaram.
pub static OCUPADO_NS: AtomicU64 = AtomicU64::new(0);
pub static SOM_NS: AtomicU64 = AtomicU64::new(0);
pub static PIOR_MILESIMOS: AtomicU64 = AtomicU64::new(0);
pub static FALHAS: AtomicU64 = AtomicU64::new(0);

pub struct AudioHandle {
    #[cfg(target_os = "android")]
    _stream: Option<ndk::audio::AudioStream>,
}

impl AudioHandle {
    /// Para onde o som está indo agora (muda quando a REV1 é ligada ou desligada).
    pub fn status(&self) -> String {
        STATUS.lock().clone()
    }
}

/// Roda o motor num bloco (quem chama é a saída ativa) e mede quanto custou.
pub fn processar(out: &mut [f32], canais: usize) {
    let t0 = std::time::Instant::now();
    crate::engine::sem_denormais();
    match MOTOR.lock().as_mut() {
        Some(e) => e.process(out, canais),
        None => out.fill(0.0),
    }
    let ns = t0.elapsed().as_nanos() as u64;
    let dur = (out.len() / canais.max(1)) as u64 * 1_000_000_000 / FS as u64;
    OCUPADO_NS.fetch_add(ns, Relaxed);
    SOM_NS.fetch_add(dur, Relaxed);
    PIOR_MILESIMOS.fetch_max(ns * 1000 / dur.max(1), Relaxed);
}

/// Saídas para escolher em CONFIG → ÁUDIO: no Android não há escolha (REV1 ou a central).
pub fn saidas() -> Vec<(String, String)> {
    Vec::new()
}

/// Texto quando a REV1 não está tocando.
pub fn status_central() -> String {
    "SAÍDA DA CENTRAL (sem fone) · ligue a REV1".into()
}

pub fn start(cmds: rtrb::Consumer<Cmd>, trash: rtrb::Producer<Arc<Track>>, snap: SharedSnap) -> Result<AudioHandle, String> {
    *MOTOR.lock() = Some(Engine::new(FS as f64, cmds, trash, snap));
    *STATUS.lock() = status_central();
    #[cfg(target_os = "android")]
    {
        let stream = abrir_aaudio().map_err(|e| log::warn!("saída da central não abriu: {e}")).ok();
        Ok(AudioHandle { _stream: stream })
    }
    #[cfg(not(target_os = "android"))]
    {
        // PC: o motor anda no ritmo do relógio (blocos de 512), sem saída de som.
        *STATUS.lock() = "PC (sem som)".into();
        std::thread::Builder::new()
            .name("som-pc".into())
            .spawn(|| {
                let mut buf = vec![0.0f32; 512 * 2];
                let bloco = std::time::Duration::from_nanos(512 * 1_000_000_000 / FS as u64);
                let mut prox = std::time::Instant::now();
                loop {
                    processar(&mut buf, 2);
                    prox += bloco;
                    std::thread::sleep(prox.saturating_duration_since(std::time::Instant::now()));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(AudioHandle {})
    }
}

/// Saída da central (AAudio, baixa latência). A 48 kHz o Android reamostra para os 44,1 kHz do
/// mixer dela (fica mais atrasado, mas é só para quando a REV1 não está ligada).
#[cfg(target_os = "android")]
fn abrir_aaudio() -> Result<ndk::audio::AudioStream, String> {
    use ndk::audio::*;
    let stream = AudioStreamBuilder::new()
        .map_err(|e| e.to_string())?
        .direction(AudioDirection::Output)
        .performance_mode(AudioPerformanceMode::LowLatency)
        .sharing_mode(AudioSharingMode::Shared)
        .usage(AudioUsage::Media)
        .content_type(AudioContentType::Music)
        .format(AudioFormat::PCM_Float)
        .channel_count(2)
        .sample_rate(FS as i32)
        .data_callback(Box::new(|stream, dados, quadros| {
            let ch = stream.channel_count() as usize;
            let out = unsafe { std::slice::from_raw_parts_mut(dados as *mut f32, quadros as usize * ch) };
            if USB_ATIVO.load(Relaxed) {
                out.fill(0.0);
            } else {
                processar(out, ch);
            }
            AudioCallbackResult::Continue
        }))
        .error_callback(Box::new(|_, e| log::error!("saída da central: {e:?}")))
        .open_stream()
        .map_err(|e| format!("{e:?}"))?;
    stream.request_start().map_err(|e| format!("{e:?}"))?;
    let _ = stream.set_buffer_size_in_frames(stream.frames_per_burst() * 4);
    log::info!("saída da central: {} Hz, bloco {}, {:?}", stream.sample_rate(), stream.frames_per_burst(), stream.performance_mode());
    Ok(stream)
}
