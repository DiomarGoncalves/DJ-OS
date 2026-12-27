//! Leitura de arquivos de áudio e análise (waveform em 3 bandas, BPM e grade de batidas).

use crate::dsp::{Biquad, Coefs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymErr;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey};
use symphonia::core::probe::Hint;

/// Resolução da waveform: colunas por segundo de música.
pub const BINS_PER_SEC: f64 = 150.0;
/// Versão do detector de BPM. 2 (2026-11-08): confere 2 e 4 batidas (acerta o funk, que saía com
/// 2/3 do BPM). Análises com versão menor medem o BPM de novo (os cues ficam).
pub const BPM_V: u8 = 2;

static NEXT_GEN: AtomicU64 = AtomicU64::new(1);

/// Amplitude de pico por coluna em cada banda (0-255).
#[derive(Clone)]
pub struct Waveform {
    pub low: Vec<u8>,
    pub mid: Vec<u8>,
    pub high: Vec<u8>,
}

pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub sr: f64,
    pub frames: usize,
    /// Amostras estéreo intercaladas (L, R, L, R...).
    pub data: Vec<f32>,
    pub wave: Waveform,
    /// Grade de batidas: BPM (0 quando não foi possível detectar) e posição (em frames) da primeira
    /// batida. Atômicos: o ajuste da grade muda com a música tocando, sem travar o áudio.
    bpm: AtomicU64,
    first_beat: AtomicU64,
    /// Tom guardado como em `key::to_raw` (0 = não analisado).
    pub key: u8,
    /// Volume percebido (LUFS) para o ganho automático: NaN = não analisado, -inf = silêncio.
    pub loudness: f32,
    /// Identificador único desta carga.
    pub gen: u64,
    /// Música ainda sendo aberta enquanto já toca (LOAD rápido): as amostras chegam aos poucos aqui
    /// e `data` fica vazio.
    parcial: Option<Parcial>,
}

/// Amostras de uma música aberta aos poucos. Atômicas: a thread que abre escreve depois de
/// `pronto` enquanto o som lê antes dele (no x86 a leitura é uma leitura comum, sem custo).
struct Parcial {
    buf: Box<[AtomicU32]>,
    /// Quadros já abertos.
    pronto: AtomicUsize,
}

impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Track({})", self.title)
    }
}

impl Track {
    #[inline]
    fn frame(&self, i: isize) -> (f32, f32) {
        if i < 0 || i as usize >= self.frames {
            (0.0, 0.0)
        } else if let Some(p) = &self.parcial {
            // Trecho ainda não aberto (pulou para longe logo depois do LOAD): silêncio.
            if i as usize >= p.pronto.load(Ordering::Acquire) {
                return (0.0, 0.0);
            }
            let j = i as usize * 2;
            (f32::from_bits(p.buf[j].load(Ordering::Relaxed)), f32::from_bits(p.buf[j + 1].load(Ordering::Relaxed)))
        } else {
            let j = i as usize * 2;
            (self.data[j], self.data[j + 1])
        }
    }

    /// Leitura com interpolação Hermite (boa qualidade para pitch e scratch).
    #[inline]
    pub fn sample(&self, pos: f64) -> (f32, f32) {
        let fl = pos.floor();
        let t = (pos - fl) as f32;
        let i = fl as isize;
        let (am, bm) = self.frame(i - 1);
        let (a0, b0) = self.frame(i);
        let (a1, b1) = self.frame(i + 1);
        let (a2, b2) = self.frame(i + 2);
        (hermite(am, a0, a1, a2, t), hermite(bm, b0, b1, b2, t))
    }

    pub fn bpm(&self) -> f64 {
        f64::from_bits(self.bpm.load(Ordering::Relaxed))
    }

    pub fn first_beat(&self) -> f64 {
        f64::from_bits(self.first_beat.load(Ordering::Relaxed))
    }

    /// Ajuste da grade (BPM e primeira batida), valendo na hora para o motor e a tela.
    pub fn set_grid(&self, bpm: f64, first_beat: f64) {
        self.bpm.store(bpm.to_bits(), Ordering::Relaxed);
        self.first_beat.store(first_beat.to_bits(), Ordering::Relaxed);
    }

    pub fn bpm_or_default(&self) -> f64 {
        let bpm = self.bpm();
        if bpm > 0.0 {
            bpm
        } else {
            120.0
        }
    }

    /// Frames por batida.
    pub fn beat_len(&self) -> f64 {
        self.sr * 60.0 / self.bpm_or_default()
    }

    pub fn beats_at(&self, pos: f64) -> f64 {
        (pos - self.first_beat()) / self.beat_len()
    }

    pub fn pos_of_beat(&self, b: f64) -> f64 {
        self.first_beat() + b * self.beat_len()
    }

    pub fn duration_secs(&self) -> f64 {
        self.frames as f64 / self.sr
    }

    pub fn display_name(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.artist, self.title)
        }
    }
}

#[inline]
fn hermite(xm1: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x1 - xm1);
    let c2 = xm1 - 2.5 * x0 + 2.0 * x1 - 0.5 * x2;
    let c3 = 0.5 * (x2 - xm1) + 1.5 * (x0 - x1);
    ((c3 * t + c2) * t + c1) * t + x0
}

/// Separa "Artista - Título" a partir do nome do arquivo.
pub fn names_from_path(path: &Path) -> (String, String) {
    let stem = compose_accents(&path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
    // Número da faixa no começo ("018 - ", "01. ", "7 "): sai do nome. Arquivos numerados
    // costumam vir como "número - música - artista"; sem número, "artista - música".
    let digits = stem.chars().take_while(|c| c.is_ascii_digit()).count();
    let rest = stem[digits..].trim_start_matches([' ', '-', '.', '_']);
    let numbered = (1..=3).contains(&digits) && rest.len() < stem.len() - digits && !rest.is_empty();
    let name = if numbered { rest } else { stem.as_str() };
    match name.split_once(" - ") {
        Some((a, b)) if numbered => (a.trim().to_string(), b.trim().to_string()),
        Some((a, t)) => (t.trim().to_string(), a.trim().to_string()),
        None => (name.to_string(), String::new()),
    }
}

/// Junta letra + acento separado (ex.: "e" + acento agudo combinante → "é"). Alguns arquivos vêm
/// assim e a fonte da tela mostraria um quadradinho no lugar do acento.
pub fn compose_accents(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let mark = match c {
            '\u{0300}' => Some(0),
            '\u{0301}' => Some(1),
            '\u{0302}' => Some(2),
            '\u{0303}' => Some(3),
            '\u{0308}' => Some(4),
            '\u{0327}' => Some(5),
            _ => None,
        };
        let Some(m) = mark else {
            out.push(c);
            continue;
        };
        // Grave, agudo, circunflexo, til, trema, cedilha.
        const TABLE: [(char, [char; 6]); 12] = [
            ('a', ['à', 'á', 'â', 'ã', 'ä', 'a']),
            ('e', ['è', 'é', 'ê', 'e', 'ë', 'e']),
            ('i', ['ì', 'í', 'î', 'i', 'ï', 'i']),
            ('o', ['ò', 'ó', 'ô', 'õ', 'ö', 'o']),
            ('u', ['ù', 'ú', 'û', 'u', 'ü', 'u']),
            ('c', ['c', 'c', 'c', 'c', 'c', 'ç']),
            ('A', ['À', 'Á', 'Â', 'Ã', 'Ä', 'A']),
            ('E', ['È', 'É', 'Ê', 'E', 'Ë', 'E']),
            ('I', ['Ì', 'Í', 'Î', 'I', 'Ï', 'I']),
            ('O', ['Ò', 'Ó', 'Ô', 'Õ', 'Ö', 'O']),
            ('U', ['Ù', 'Ú', 'Û', 'U', 'Ü', 'U']),
            ('C', ['C', 'C', 'C', 'C', 'C', 'Ç']),
        ];
        let composed = out.chars().last().and_then(|base| TABLE.iter().find(|(b, _)| *b == base)).map(|(b, v)| (*b, v[m]));
        match composed {
            Some((base, done)) if done != base => {
                out.pop();
                out.push(done);
            }
            // Combinação que não existe aqui: descarta o acento solto (melhor que o quadradinho).
            _ => {}
        }
    }
    out
}

fn read_tags(rev: &MetadataRevision, title: &mut String, artist: &mut String) {
    for tag in rev.tags() {
        match tag.std_key {
            Some(StandardTagKey::TrackTitle) => *title = compose_accents(&tag.value.to_string()),
            Some(StandardTagKey::Artist) => *artist = compose_accents(&tag.value.to_string()),
            _ => {}
        }
    }
}

/// Decodifica o arquivo inteiro para estéreo f32. Retorna (amostras, taxa, título, artista).
/// Quanto da música que está sendo aberta já foi lido (0 a 100; 100 = lendo pronto, analisando).
/// Um set de uma hora leva mais de um minuto num computador antigo: a tela mostra o andamento.
pub static ABRINDO_PCT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Arquivo de áudio aberto, entregando as amostras pacote a pacote.
struct Abridor {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    sr: f64,
    /// Quadros que o arquivo diz ter (nem todo formato diz).
    total: Option<u64>,
    title: String,
    artist: String,
}

impl Abridor {
    fn new(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("não abriu o arquivo: {e}"))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mut probed = symphonia::default::get_probe()
            .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| format!("formato não suportado: {e}"))?;

        let (mut title, mut artist) = (String::new(), String::new());
        if let Some(md) = probed.metadata.get() {
            if let Some(rev) = md.current() {
                read_tags(rev, &mut title, &mut artist);
            }
        }
        let mut format = probed.format;
        if let Some(rev) = format.metadata().current() {
            read_tags(rev, &mut title, &mut artist);
        }

        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("o arquivo não tem áudio")?;
        let track_id = track.id;
        let sr = track.codec_params.sample_rate.unwrap_or(44100) as f64;
        let decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("codec não suportado: {e}"))?;
        let total = track.codec_params.n_frames.filter(|n| *n > 0);
        Ok(Self { format, decoder, track_id, sr, total, title, artist })
    }

    /// Abre o próximo pacote e entrega cada quadro (L, R) a `out`. `Ok(false)`: acabou o arquivo.
    /// `vazio`: ainda não saiu nenhuma amostra (um erro logo no começo é erro de leitura).
    fn proximo(&mut self, vazio: bool, out: &mut impl FnMut(f32, f32)) -> Result<bool, String> {
        let packet = match self.format.next_packet() {
            Ok(p) => p,
            Err(SymErr::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(SymErr::ResetRequired) => return Ok(false),
            Err(e) => {
                if vazio {
                    return Err(format!("erro de leitura: {e}"));
                }
                return Ok(false);
            }
        };
        if packet.track_id() != self.track_id {
            return Ok(true);
        }
        match self.decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let ch = spec.channels.count().max(1);
                let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buf.copy_interleaved_ref(decoded);
                let s = buf.samples();
                if ch == 1 {
                    for &v in s {
                        out(v, v);
                    }
                } else {
                    for f in s.chunks_exact(ch) {
                        out(f[0], f[1]);
                    }
                }
                Ok(true)
            }
            Err(SymErr::DecodeError(_)) => Ok(true),
            Err(e) => Err(format!("erro ao decodificar: {e}")),
        }
    }
}

/// Música lida aos poucos, a partir de um ponto (pré-escuta do browser): não abre o arquivo
/// inteiro na memória.
pub struct Leitor {
    a: Abridor,
    /// Taxa do arquivo e a duração (se o formato disser).
    pub sr: f64,
    pub dur_s: Option<f64>,
}

impl Leitor {
    /// Abre e pula para `inicio_s` segundos (formato que não deixa pular começa do início).
    pub fn abrir(path: &Path, inicio_s: f64) -> Result<Self, String> {
        use symphonia::core::formats::{SeekMode, SeekTo};
        use symphonia::core::units::Time;
        let mut a = Abridor::new(path)?;
        let sr = a.sr;
        let dur_s = a.total.map(|n| n as f64 / sr);
        if inicio_s > 0.0 {
            let to = SeekTo::Time { time: Time::from(inicio_s), track_id: Some(a.track_id) };
            if a.format.seek(SeekMode::Coarse, to).is_ok() {
                a.decoder.reset();
            }
        }
        Ok(Self { a, sr, dur_s })
    }

    /// Lê o próximo pedaço, entregando cada quadro (L, R). `Ok(false)`: acabou a música.
    pub fn ler(&mut self, out: &mut impl FnMut(f32, f32)) -> Result<bool, String> {
        self.a.proximo(false, out)
    }
}

fn decode(path: &Path) -> Result<(Vec<f32>, f64, String, String), String> {
    ABRINDO_PCT.store(0, Ordering::Relaxed);
    let mut a = Abridor::new(path)?;
    let mut data: Vec<f32> = Vec::new();
    if let Some(n) = a.total {
        data.reserve(n as usize * 2);
    }
    loop {
        if let Some(n) = a.total {
            ABRINDO_PCT.store(((data.len() as u64 / 2 * 100) / n).min(99) as u8, Ordering::Relaxed);
        }
        let vazio = data.is_empty();
        if !a.proximo(vazio, &mut |l, r| {
            data.push(l);
            data.push(r);
        })? {
            break;
        }
    }
    if data.is_empty() {
        return Err("o arquivo está vazio".into());
    }
    ABRINDO_PCT.store(100, Ordering::Relaxed);
    Ok((data, a.sr, a.title, a.artist))
}

/// LOAD rápido (como nas CDJs) de uma música já analisada: abre só até o quadro `ate` (o cue) mais
/// 8 segundos, devolve a música pronta para tocar e continua abrindo o resto numa thread
/// (com a prioridade de quem chamou). Pular para um trecho ainda não aberto dá silêncio até ele
/// abrir (no notebook antigo a música inteira abre em poucos segundos).
///
/// `depois` roda nessa thread quando a música termina de abrir, com as amostras (para medir de
/// novo o BPM de uma análise antiga); não roda se a música foi trocada antes.
///
/// Só funciona com formatos que dizem o tamanho (MP3 com cabeçalho, FLAC, M4A, WAV...); nos
/// outros devolve erro e quem chamou abre do jeito normal.
/// Disco USB saindo (aviso do Android antes de desmontar): quem lê música de disco USB por trás
/// solta o arquivo, senão o Android mata o app. A música fica tocando até onde já abriu.
pub static DISCO_SAINDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Pendrive/SSD/HD ligado na USB (não a memória do aparelho nem o disco do PC).
pub fn disco_usb(p: &Path) -> bool {
    (p.starts_with("/storage") && !p.starts_with("/storage/emulated")) || p.starts_with("/media") || p.starts_with("/run/media")
}

pub fn abrir_aos_poucos(path: &Path, cached: Cached, ate: f64, depois: Option<Box<dyn FnOnce(&Arc<Track>, Vec<f32>) + Send>>) -> Result<Arc<Track>, String> {
    let mut a = Abridor::new(path)?;
    let n = a.total.ok_or("o arquivo não diz o tamanho")? as usize;
    // Zerado pelo sistema (calloc): reservar 1 GB de um set longo não custa nada.
    let buf: Box<[AtomicU32]> = {
        let v = vec![0u32; n * 2].into_boxed_slice();
        let len = v.len();
        let p = Box::into_raw(v) as *mut AtomicU32;
        // SAFETY: AtomicU32 tem a mesma representação na memória que u32.
        unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, len)) }
    };
    let (ft, fa) = names_from_path(path);
    let title = if a.title.is_empty() { ft } else { std::mem::take(&mut a.title) };
    let artist = if a.artist.is_empty() { fa } else { std::mem::take(&mut a.artist) };
    let (wave, bpm, first_beat, key, loudness) = cached;
    let t = Arc::new(Track {
        path: path.to_path_buf(),
        title,
        artist,
        sr: a.sr,
        frames: n,
        data: Vec::new(),
        wave,
        bpm: AtomicU64::new(bpm.to_bits()),
        first_beat: AtomicU64::new(first_beat.to_bits()),
        key,
        loudness,
        gen: NEXT_GEN.fetch_add(1, Ordering::Relaxed),
        parcial: Some(Parcial { buf, pronto: AtomicUsize::new(0) }),
    });
    let p = t.parcial.as_ref().expect("parcial");
    let mut w = 0usize;
    // Escreve um quadro; os que passam do tamanho anunciado ficam de fora.
    fn escreve(p: &Parcial, w: &mut usize, l: f32, r: f32) {
        if *w * 2 + 1 < p.buf.len() {
            p.buf[*w * 2].store(l.to_bits(), Ordering::Relaxed);
            p.buf[*w * 2 + 1].store(r.to_bits(), Ordering::Relaxed);
            *w += 1;
        }
    }
    let alvo = ((ate.max(0.0) + 8.0 * a.sr) as usize).min(n);
    ABRINDO_PCT.store(0, Ordering::Relaxed);
    let mut acabou = false;
    while w < alvo {
        ABRINDO_PCT.store((w * 100 / alvo.max(1)).min(99) as u8, Ordering::Relaxed);
        let vazio = w == 0;
        if !a.proximo(vazio, &mut |l, r| escreve(p, &mut w, l, r))? {
            acabou = true;
            break;
        }
    }
    if w == 0 {
        return Err("o arquivo está vazio".into());
    }
    p.pronto.store(w, Ordering::Release);
    ABRINDO_PCT.store(100, Ordering::Relaxed);
    if acabou && depois.is_none() {
        return Ok(t);
    }
    let t2 = t.clone();
    let usb = disco_usb(path);
    std::thread::Builder::new()
        .name("abrindo".into())
        .spawn(move || {
            let p = t2.parcial.as_ref().expect("parcial");
            let mut w = w;
            let mut passo = 0usize;
            while !acabou {
                if usb && DISCO_SAINDO.load(Ordering::Relaxed) {
                    break;
                }
                match a.proximo(false, &mut |l, r| escreve(p, &mut w, l, r)) {
                    Ok(true) => {}
                    _ => acabou = true,
                }
                passo += 1;
                if passo % 16 == 0 || acabou {
                    p.pronto.store(w, Ordering::Release);
                    // A música foi trocada (só esta thread segura ela): para de abrir.
                    if Arc::strong_count(&t2) == 1 {
                        return;
                    }
                }
            }
            p.pronto.store(w, Ordering::Release);
            if let Some(f) = depois {
                // Até 10 min (a cópia de um set longo pesaria na memória do notebook antigo).
                if Arc::strong_count(&t2) > 1 && (w as f64) < 600.0 * t2.sr {
                    let data: Vec<f32> = p.buf[..w * 2].iter().map(|x| f32::from_bits(x.load(Ordering::Relaxed))).collect();
                    f(&t2, data);
                }
            }
        })
        .map_err(|e| format!("thread: {e}"))?;
    Ok(t)
}

/// Mede de novo o BPM e a primeira batida (para a análise feita pelo detector antigo).
pub fn medir_bpm(data: &[f32], sr: f64) -> (f64, f64) {
    detect_bpm(&waveform(data, sr).1, sr)
}

/// Carrega e analisa uma música. `analyze = false` pula a detecção de BPM (samples curtos).
pub fn load(path: &Path, analyze: bool) -> Result<Track, String> {
    load_cached(path, analyze, None)
}

/// Análise já salva: waveform, BPM (NaN = medir de novo), primeira batida, tom (0 = não
/// analisado) e volume (NaN = não analisado).
pub type Cached = (Waveform, f64, f64, u8, f32);

/// Como `load`, mas reaproveita a análise já salva (sem analisar de novo). Se a análise salva
/// for de antes do tom existir, calcula só o tom.
pub fn load_cached(path: &Path, analyze: bool, cached: Option<Cached>) -> Result<Track, String> {
    let (data, sr, mut title, mut artist) = decode(path)?;
    let (ft, fa) = names_from_path(path);
    if title.is_empty() {
        title = ft;
    }
    if artist.is_empty() {
        artist = fa;
    }
    let frames = data.len() / 2;
    let measure = |data: &[f32]| crate::loudness::measure(data, sr).unwrap_or(f32::NEG_INFINITY);
    let (wave, bpm, first_beat, key, loudness) = match cached {
        // Análise de antes do tom/volume existirem: calcula só o que falta.
        Some((w, b, f, k, l)) => {
            // BPM de um detector antigo: mede de novo (só o BPM e a grade).
            let (b, f) = if b.is_nan() {
                if analyze {
                    detect_bpm(&waveform(&data, sr).1, sr)
                } else {
                    (0.0, 0.0)
                }
            } else {
                (b, f)
            };
            (
            w,
            b,
            f,
            if k == crate::key::RAW_UNKNOWN && analyze { crate::key::to_raw(crate::key::detect(&data, sr)) } else { k },
            if l.is_nan() && analyze { measure(&data) } else { l },
            )
        }
        None => {
            let (wave, onset) = waveform(&data, sr);
            let (bpm, first_beat) = if analyze { detect_bpm(&onset, sr) } else { (0.0, 0.0) };
            let key = if analyze { crate::key::to_raw(crate::key::detect(&data, sr)) } else { crate::key::RAW_UNKNOWN };
            let loudness = if analyze { measure(&data) } else { f32::NAN };
            (wave, bpm, first_beat, key, loudness)
        }
    };
    Ok(Track {
        path: path.to_path_buf(),
        title,
        artist,
        sr,
        frames,
        data,
        wave,
        bpm: AtomicU64::new(bpm.to_bits()),
        first_beat: AtomicU64::new(first_beat.to_bits()),
        key,
        loudness,
        gen: NEXT_GEN.fetch_add(1, Ordering::Relaxed),
        parcial: None,
    })
}

/// Calcula a waveform em 3 bandas e a curva de ataques usada no BPM.
fn waveform(data: &[f32], sr: f64) -> (Waveform, Vec<f32>) {
    let frames = data.len() / 2;
    let hop = (sr / BINS_PER_SEC).round().max(1.0) as usize;
    let nb = frames / hop + 1;
    let fs = sr as f32;
    let mut lp = [Biquad::new(Coefs::lowpass(fs, 220.0, 0.7071)); 2];
    let mut hp = [Biquad::new(Coefs::highpass(fs, 2200.0, 0.7071)); 2];
    let (mut low, mut mid, mut high) = (vec![0f32; nb], vec![0f32; nb], vec![0f32; nb]);
    let mut energy = vec![0f32; nb];
    for i in 0..frames {
        let m = 0.5 * (data[2 * i] + data[2 * i + 1]);
        let l0 = lp[0].process(m);
        let l = lp[1].process(l0);
        let h0 = hp[0].process(m);
        let h = hp[1].process(h0);
        let md = m - l - h;
        let b = i / hop;
        low[b] = low[b].max(l.abs());
        mid[b] = mid[b].max(md.abs());
        high[b] = high[b].max(h.abs());
        energy[b] += m * m + 2.0 * l * l;
    }
    let peak = low.iter().chain(mid.iter()).chain(high.iter()).fold(1e-6f32, |a, &b| a.max(b));
    let q = |v: &Vec<f32>| v.iter().map(|&x| ((x / peak).powf(0.8) * 255.0).min(255.0) as u8).collect();
    let wave = Waveform { low: q(&low), mid: q(&mid), high: q(&high) };

    // Ataques: aumento de energia em escala log, com a média local subtraída.
    let le: Vec<f32> = energy.iter().map(|&e| (e / hop as f32 + 1e-7).ln()).collect();
    let mut onset = vec![0f32; nb];
    for i in 1..nb {
        onset[i] = (le[i] - le[i - 1]).max(0.0);
    }
    let w = BINS_PER_SEC as usize / 2;
    let mut acc: f32 = onset.iter().take(2 * w + 1).sum();
    let mut out = vec![0f32; nb];
    for i in 0..nb {
        let avg = acc / (2 * w + 1) as f32;
        out[i] = (onset[i] - avg).max(0.0);
        if i + w + 1 < nb {
            acc += onset[i + w + 1];
        }
        if i >= w {
            acc -= onset[i - w];
        }
    }
    (wave, out)
}

/// Detecta BPM e a posição da primeira batida. Assume tempo constante.
fn detect_bpm(onset: &[f32], sr: f64) -> (f64, f64) {
    let n = onset.len();
    if n < (BINS_PER_SEC * 10.0) as usize {
        return (0.0, 0.0);
    }
    // 1) Autocorrelação grossa entre 70 e 180 BPM. Cada candidato é conferido também em 2 e 4
    //    batidas (o compasso): ritmos quebrados como o tamborzão do funk (3+3+2) têm um pico forte
    //    em 1,5 batida, que sozinho daria 130 × 2/3 = 86,7 BPM; mas só a batida certa se repete
    //    certinho a cada 2 e 4 batidas. Preferência suave por ~120.
    let lag_of = |bpm: f64| BINS_PER_SEC * 60.0 / bpm;
    let (lmin, lmax) = (lag_of(180.0).floor() as usize, lag_of(70.0).ceil() as usize);
    let top = (4 * lmax + 2).min(n / 2);
    let mut ac = vec![0.0f64; top + 1];
    for (lag, v) in ac.iter_mut().enumerate().skip(lmin.saturating_sub(1)) {
        let mut s = 0.0f64;
        for i in 0..n - lag {
            s += (onset[i] * onset[i + lag]) as f64;
        }
        *v = s / (n - lag) as f64;
    }
    // Pico perto de `l` (o período certo quase nunca é um número inteiro de colunas).
    let acm = |l: usize| -> f64 {
        if l + 1 > top {
            return 0.0;
        }
        ac[l - 1].max(ac[l]).max(ac[l + 1])
    };
    // Pesos iguais para 1, 2 e 4 batidas: medido em 85 eletrofunks (de 40 para 65 em 130 BPM,
    // nenhum mais em 86,66) e 103 house (sem mudança, fora 2 mixagens com vários BPMs).
    let mut best = (0.0f64, 0usize);
    for lag in lmin..=lmax {
        let bpm = BINS_PER_SEC * 60.0 / lag as f64;
        let prior = (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp();
        let score = (acm(lag) + acm(2 * lag) + acm(4 * lag)) * prior;
        if score > best.0 {
            best = (score, lag);
        }
    }
    if best.1 == 0 {
        return (0.0, 0.0);
    }
    let coarse = BINS_PER_SEC * 60.0 / best.1 as f64;

    // 2) Refinamento fino: varre BPM e fase somando os ataques sobre a grade.
    let mut fine = (f64::MIN, coarse, 0.0f64);
    let mut bpm = coarse - 2.5;
    while bpm <= coarse + 2.5 {
        let period = lag_of(bpm);
        let mut phase = 0.0;
        while phase < period {
            let mut s = 0.0f64;
            let mut p = phase;
            while (p as usize) < n {
                s += onset[p.round() as usize % n] as f64;
                p += period;
            }
            if s > fine.0 {
                fine = (s, bpm, phase);
            }
            phase += 1.0;
        }
        bpm += 0.02;
    }
    let mut bpm = fine.1;
    if (bpm - bpm.round()).abs() < 0.06 {
        bpm = bpm.round();
    } else {
        bpm = (bpm * 100.0).round() / 100.0;
    }
    let hop = (sr / BINS_PER_SEC).round();
    (bpm, fine.2 * hop)
}

/// Música sintética para os testes: senoide com um clique em cada batida, BPM e grade conhecidos.
#[doc(hidden)]
pub fn synthetic(secs: f64, sr: f64, bpm: f64, first_beat_secs: f64) -> Track {
    let frames = (secs * sr) as usize;
    let beat = 60.0 / bpm;
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / sr;
        let mut v = 0.3 * (2.0 * std::f64::consts::PI * 220.0 * t).sin();
        let since = (t - first_beat_secs).rem_euclid(beat);
        if t >= first_beat_secs && since < 0.005 {
            v += 0.6;
        }
        data.push(v as f32);
        data.push(v as f32);
    }
    Track {
        path: PathBuf::from("teste.wav"),
        title: "Teste".into(),
        artist: String::new(),
        sr,
        frames,
        data,
        wave: Waveform { low: Vec::new(), mid: Vec::new(), high: Vec::new() },
        bpm: AtomicU64::new(bpm.to_bits()),
        first_beat: AtomicU64::new((first_beat_secs * sr).to_bits()),
        key: crate::key::RAW_UNKNOWN,
        loudness: f32::NAN,
        gen: NEXT_GEN.fetch_add(1, Ordering::Relaxed),
        parcial: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_do_arquivo_com_numero_e_acento_separado() {
        let (t, a) = names_from_path(Path::new("/x/018 - Vingança - Mc Jacare\u{0301}, dj andreoli.mp3"));
        assert_eq!((t.as_str(), a.as_str()), ("Vingança", "Mc Jacaré, dj andreoli"));
        let (t, a) = names_from_path(Path::new("/x/Artista - Noite Longa.flac"));
        assert_eq!((t.as_str(), a.as_str()), ("Noite Longa", "Artista"));
        let (t, a) = names_from_path(Path::new("/x/01. Faixa.mp3"));
        assert_eq!((t.as_str(), a.as_str()), ("Faixa", ""));
        let (t, _) = names_from_path(Path::new("/x/2024 Hits - DJ.mp3"));
        assert_eq!(t, "DJ", "ano com 4 dígitos não é número de faixa");
        assert_eq!(compose_accents("Sa\u{0303}o Joa\u{0303}o c\u{0327}"), "São João ç");
    }
    /// Compara a música aberta aos poucos com a aberta inteira, quadro a quadro, esperando a
    /// thread terminar.
    fn confere_aos_poucos(f: &Path) -> (usize, f64, f64) {
        let t0 = std::time::Instant::now();
        let inteira = load(f, false).unwrap();
        let t_inteira = t0.elapsed().as_secs_f64();
        let w = Waveform { low: vec![1], mid: vec![1], high: vec![1] };
        let t1 = std::time::Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        let t = abrir_aos_poucos(f, (w, 120.0, 0.0, 1, -9.0), 0.0, Some(Box::new(move |_t: &Arc<Track>, d: Vec<f32>| tx.send(d.len()).unwrap()))).unwrap();
        let t_rapido = t1.elapsed().as_secs_f64();
        let _ = rx.recv_timeout(std::time::Duration::from_secs(60));
        assert_eq!(t.frames, inteira.frames, "tamanho diferente");
        for i in 0..t.frames as isize {
            assert_eq!(t.frame(i), inteira.frame(i), "quadro {i} diferente");
        }
        (t.frames, t_inteira, t_rapido)
    }

    #[test]
    fn aos_poucos_igual_a_inteira() {
        let dir = std::env::temp_dir().join(format!("djos-aos-poucos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("teste.wav");
        let (sr, n) = (44100u32, 44100u32 * 20);
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + n * 4).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(n * 4).to_le_bytes());
        for i in 0..n {
            let v = ((i as f32 * 0.05).sin() * 12000.0) as i16;
            b.extend_from_slice(&v.to_le_bytes());
            b.extend_from_slice(&(-v).to_le_bytes());
        }
        std::fs::write(&f, b).unwrap();
        let (frames, _, _) = confere_aos_poucos(&f);
        assert_eq!(frames, n as usize);
        // Logo depois do LOAD: o começo está aberto (cue + 8 s).
        let w = Waveform { low: vec![1], mid: vec![1], high: vec![1] };
        let t = abrir_aos_poucos(&f, (w, 120.0, 0.0, 1, -9.0), 0.0, None).unwrap();
        assert!(t.frame(44100 * 7).0 != 0.0 || t.frame(44100 * 7 + 1).0 != 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Músicas de verdade: `DJOS_PASTA=<pasta> cargo test -p dj-os-analise aos_poucos_musicas -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn aos_poucos_musicas() {
        let Some(d) = std::env::var_os("DJOS_PASTA") else { return };
        let mut fs: Vec<PathBuf> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        fs.sort();
        for f in fs.iter().take(12) {
            match Abridor::new(f).map(|a| a.total) {
                Ok(Some(_)) => {
                    let (n, ti, tr) = confere_aos_poucos(f);
                    println!("OK  {:5.0} s  inteira {ti:5.2} s  rápido {tr:5.3} s  {}", n as f64 / 44100.0, f.display());
                }
                Ok(None) => println!("SEM TAMANHO (abre inteira)  {}", f.display()),
                Err(e) => println!("ERRO {e}  {}", f.display()),
            }
        }
    }
}

