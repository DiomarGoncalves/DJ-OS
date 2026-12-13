//! Restos da saída PipeWire do Linux que o resto do programa ainda usa (textos e ajustes). O som
//! da versão Android sai por `audio_out.rs` (REV1 pela USB ou AAudio).
use std::sync::atomic::AtomicU32;

/// Folga do som pedida em CONFIG → ÁUDIO (amostras por bloco); no Android a fila da USB é fixa.
pub static BUFFER: AtomicU32 = AtomicU32::new(512);
/// Saída escolhida em CONFIG → ÁUDIO (no Android não há escolha: REV1 ou a saída da central).
pub static PREFERIDA: parking_lot::Mutex<String> = parking_lot::const_mutex(String::new());
pub const NO_OUTPUT: &str = "SEM SAÍDA DE SOM · ligue a REV1";

/// Temperatura (°C, a maior das zonas) e MHz do processador, para o registro da sessão.
pub fn temperatura_e_mhz() -> (Option<i64>, Option<i64>) {
    let mut t = None;
    if let Ok(rd) = std::fs::read_dir("/sys/class/thermal") {
        for z in rd.flatten() {
            if let Some(v) = std::fs::read_to_string(z.path().join("temp")).ok().and_then(|s| s.trim().parse::<i64>().ok()) {
                t = t.max(Some(v / 1000));
            }
        }
    }
    let mhz = std::fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").ok().and_then(|v| v.trim().parse::<i64>().ok()).map(|k| k / 1000);
    (t, mhz)
}
