//! Navegador de músicas igual ao do VirtualDJ: árvore de pastas (pendrives, SSDs e músicas
//! internas) e lista de músicas da pasta selecionada, mais a pesquisa em todas as unidades.

use crate::track::names_from_path;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use dj_os_analise::prepare::is_audio;
const MAX_RESULTS: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Folders,
    Tracks,
    Prepare,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    Source,
    Dir,
    Search,
    /// "Tocadas hoje": o histórico da noite (nó virtual, sem pasta).
    History,
    /// "Combina com o deck N": BPM e tom que combinam com o que está tocando no ar.
    Combina,
    /// "Automix · fila": as músicas da fila, na ordem em que o automix toca (topo da árvore,
    /// só com o automix ligado ou com música na fila).
    Fila,
    /// Playlist .m3u/.m3u8 (do pendrive, do VirtualDJ/rekordbox, ou salva no aparelho).
    M3u,
    /// Pendrive do rekordbox: todas as músicas, uma pasta de playlists ou uma playlist (pelo
    /// número no banco). O caminho do nó é a raiz do pendrive.
    RbRoot,
    RbFolder(u32),
    RbPlaylist(u32),
}

impl NodeKind {
    /// Nó sem pasta de verdade por trás (pesquisa, histórico).
    pub fn is_virtual(self) -> bool {
        matches!(self, NodeKind::Search | NodeKind::History | NodeKind::Combina | NodeKind::Fila)
    }

    /// Item das playlists do rekordbox (não é uma pasta: não se copia nem se abre como pasta).
    /// Uma playlist (não é pasta: não se copia nem se abre como pasta).
    pub fn is_playlist(self) -> bool {
        matches!(self, NodeKind::M3u)
    }

    pub fn is_rekordbox(self) -> bool {
        matches!(self, NodeKind::RbRoot | NodeKind::RbFolder(_) | NodeKind::RbPlaylist(_))
    }
}

/// Uma linha da árvore de pastas.
#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub path: PathBuf,
    pub depth: usize,
    pub kind: NodeKind,
    pub expanded: bool,
    pub has_children: bool,
}

#[derive(Clone, Debug)]
pub struct TrackEntry {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub ext: String,
    /// BPM já analisado (memória da música), se houver.
    pub bpm: Option<f64>,
    /// Tom já analisado (0-23, veja `key`), se houver.
    pub key: Option<u8>,
    /// Hora em que tocou (só nas "Tocadas hoje").
    pub when: Option<String>,
    /// Número da faixa no começo do nome do arquivo ("01 - ...", a ordem da playlist baixada).
    pub num: Option<u32>,
}

/// Número no começo do nome do arquivo (1 a 3 dígitos seguidos de espaço, "-", "." ou "_").
pub fn numero_da_faixa(p: &Path) -> Option<u32> {
    let stem = p.file_stem()?.to_string_lossy();
    let d = stem.chars().take_while(|c| c.is_ascii_digit()).count();
    let depois = stem[d..].chars().next();
    ((1..=3).contains(&d) && depois.is_some_and(|c| matches!(c, ' ' | '-' | '.' | '_'))).then(|| stem[..d].parse().ok()).flatten()
}

impl TrackEntry {
    pub fn from_path(p: &Path) -> Self {
        let (title, artist) = names_from_path(p);
        let ext = p.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
        Self { path: p.to_path_buf(), title, artist, ext, bpm: None, key: None, when: None, num: numero_da_faixa(p) }
    }

    /// Completa com o BPM e o tom guardados na memória da música (se já analisada).
    fn with_saved(mut self) -> Self {
        if let Some(p) = crate::store::peek(&self.path) {
            self.bpm = Some(p.bpm);
            self.key = crate::key::from_raw(p.key);
        }
        self
    }

    /// Música do banco do rekordbox: nome, artista, BPM e tom dele. Não abre nada no pendrive
    /// (a lista de todas as músicas pode ter milhares).
    fn from_rekordbox(t: &crate::rekordbox::RbTrack) -> Self {
        let mut e = Self::from_path(&t.path);
        e.title = t.title.clone();
        if !t.artist.is_empty() {
            e.artist = t.artist.clone();
        }
        e.bpm = (t.bpm > 0.0).then_some(t.bpm);
        e.key = crate::key::from_raw(t.key);
        e
    }
}

/// Índice de busca: todas as músicas das unidades, com o texto já normalizado.
#[derive(Default)]
pub struct Index {
    pub entries: Vec<(String, TrackEntry)>,
    pub scanning: bool,
    /// Sobe cada vez que a lista é trocada (o "Combina com" refaz a dele).
    pub versao: u64,
}

/// Minúsculas, sem acentos e só letras/números separados por espaço.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c if c.is_alphanumeric() => c,
            _ => ' ',
        };
        out.push(c);
    }
    out
}

/// Todas as palavras da busca precisam aparecer (em qualquer ordem).
pub fn matches(key: &str, words: &[String]) -> bool {
    !words.is_empty() && words.iter().all(|w| key.contains(w.as_str()))
}

fn query_words(q: &str) -> Vec<String> {
    normalize(q).split_whitespace().map(str::to_string).collect()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Pastas que o Android e o Windows criam sozinhos em qualquer pendrive ou HD: nunca têm música.
const PASTAS_SISTEMA: [&str; 7] = ["android", "lost.dir", "system volume information", "$recycle.bin", "recycler", "found.000", "msdownld.tmp"];
/// Pastas padrão do Android e pastas de capa: somem da lista quando não têm música dentro.
const PASTAS_PADRAO: [&str; 18] = [
    "movies", "music", "pictures", "dcim", "download", "downloads", "documents", "podcasts", "ringtones", "alarms",
    "notifications", "audiobooks", "recordings", "screenshots", "capa", "capas", "covers", "artwork",
];

fn is_hidden(p: &Path) -> bool {
    let Some(n) = p.file_name() else { return false };
    let n = n.to_string_lossy();
    // PIONEER: análise e banco do rekordbox (as playlists aparecem no item "rekordbox").
    if n.starts_with('.') || n == "PIONEER" {
        return true;
    }
    let low = n.to_lowercase();
    PASTAS_SISTEMA.contains(&low.as_str()) || (PASTAS_PADRAO.contains(&low.as_str()) && !tem_musica(p, 4))
}

/// Tem alguma música nesta pasta ou nas de dentro (até `fundo` níveis)? Para na primeira.
fn tem_musica(p: &Path, fundo: usize) -> bool {
    let Ok(rd) = std::fs::read_dir(p) else { return false };
    let mut sub = Vec::new();
    for e in rd.flatten() {
        let q = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            sub.push(q);
        } else if is_audio(&q) {
            return true;
        }
    }
    fundo > 0 && sub.iter().any(|s| tem_musica(s, fundo - 1))
}

/// Disco USB saindo: antes de desmontar, o Android (vold) manda SIGINT a quem tem arquivo aberto
/// nele e, se continuar aberto, mata o app 5 s depois. O aviso é segurado e tudo o que lê o disco
/// por trás (índice, BPM da lista, análise) para e fecha os arquivos.
use dj_os_analise::track::{disco_usb, DISCO_SAINDO};

pub fn disco_saindo() -> bool {
    DISCO_SAINDO.load(Ordering::Relaxed)
}

/// Chamado uma vez ao abrir o app (só no Android: no PC o Ctrl+C continua fechando).
pub fn segurar_saida_de_disco() {
    #[cfg(target_os = "android")]
    {
        extern "C" fn aviso(_: libc::c_int) {
            DISCO_SAINDO.store(true, Ordering::Relaxed);
        }
        unsafe {
            libc::signal(libc::SIGINT, aviso as *const () as libc::sighandler_t);
        }
    }
}

/// Roda `f` numa linha separada e espera no máximo `ms`. Um disco USB recém-ligado (exFAT, lido
/// pela FUSE da central enquanto o Android cataloga tudo) chega a ficar segundos sem responder,
/// e a tela não pode parar esperando: com 5 s sem responder a um toque o Android fecha o app.
/// Demorou: devolve o canal, e a resposta chega depois.
fn com_prazo<T: Send + 'static>(ms: u64, f: impl FnOnce() -> T + Send + 'static) -> Result<T, std::sync::mpsc::Receiver<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let ok = std::thread::Builder::new().name("ler-disco".into()).spawn(move || {
        let _ = tx.send(f());
    });
    if ok.is_err() {
        return Err(rx);
    }
    match rx.recv_timeout(Duration::from_millis(ms)) {
        Ok(v) => Ok(v),
        Err(_) => Err(rx),
    }
}

fn list_dirs(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p)
        // O tipo vem junto com a lista da pasta (sem consultar o disco de novo para cada uma);
        // atalho (link) é seguido para ver se é pasta.
        .map(|rd| rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()))).map(|e| e.path()).filter(|p| !is_hidden(p)).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    v
}


/// Músicas de uma pasta e das de dentro (até `fundo` níveis), cada pasta na ordem dela.
fn juntar_musicas(p: &Path, v: &mut Vec<TrackEntry>, fundo: usize) {
    v.extend(list_tracks(p));
    if fundo > 0 {
        for d in list_dirs(p) {
            juntar_musicas(&d, v, fundo - 1);
        }
    }
}

/// Músicas de um item da árvore que vêm do disco (pasta, playlist .m3u, rekordbox).
fn tracks_da_pasta(kind: NodeKind, path: &Path) -> Vec<TrackEntry> {
    match kind {
        NodeKind::M3u => ler_m3u(path).iter().map(|p| TrackEntry::from_path(p)).collect(),
        NodeKind::RbRoot | NodeKind::RbFolder(_) | NodeKind::RbPlaylist(_) => rb_tracks(path, kind),
        _ => list_tracks(path),
    }
}

fn list_tracks(p: &Path) -> Vec<TrackEntry> {
    // Pasta de um pendrive do rekordbox: nome, artista, BPM e tom vêm do banco dele.
    let rb = crate::rekordbox::find_root(p).and_then(|r| crate::rekordbox::library(&r));
    let mut v: Vec<TrackEntry> = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| is_audio(p))
                // BPM e tom guardados: lidos depois, por trás (`pedir_bpm`), para a lista aparecer
                // na hora mesmo com milhares de músicas.
                .map(|p| match rb.as_ref().and_then(|l| l.by_path(&p)) {
                    Some(t) => TrackEntry::from_rekordbox(t),
                    None => TrackEntry::from_path(&p),
                })
                .collect()
        })
        .unwrap_or_default();
    // Numeradas na ordem do número (a da playlist de onde vieram); as outras por artista.
    v.sort_by_key(|t| (t.num.unwrap_or(u32::MAX), t.artist.to_lowercase(), t.title.to_lowercase()));
    v
}

/// Músicas de um item do rekordbox: todas (em ordem de artista), as da playlist (na ordem dela)
/// ou nenhuma (pasta de playlists).
fn rb_tracks(root: &Path, kind: NodeKind) -> Vec<TrackEntry> {
    let Some(lib) = crate::rekordbox::library(root) else { return Vec::new() };
    match kind {
        NodeKind::RbRoot => {
            let mut v: Vec<TrackEntry> = lib.tracks.values().map(TrackEntry::from_rekordbox).collect();
            v.sort_by_key(|t| (t.artist.to_lowercase(), t.title.to_lowercase()));
            v
        }
        NodeKind::RbPlaylist(id) => match lib.node(id) {
            Some(crate::rekordbox::Node::Playlist { tracks, .. }) => tracks.iter().filter_map(|t| lib.tracks.get(t)).map(TrackEntry::from_rekordbox).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Unidades: pendrives/SSDs montados pelo sistema (`/media/<usuário>`, `/run/media/<usuário>`)
/// e as músicas internas. Partições do próprio PC (`/mnt`, outros usuários) ficam de fora.
pub fn sources() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    // Músicas internas aparecem sempre, mesmo vazias e sem pendrive.
    let internal = crate::app::data_dir().join("musicas");
    let _ = std::fs::create_dir_all(&internal);
    out.push(("🏠 Músicas internas".to_string(), internal));
    // Gravações do set no aparelho (só aparece depois da primeira).
    let rec = crate::record::dir();
    if std::fs::read_dir(&rec).is_ok_and(|mut d| d.next().is_some()) {
        out.push(("🎙 Records (gravações)".to_string(), rec));
    }
    // Playlists salvas no aparelho (só aparece depois da primeira).
    let pl = pasta_playlists();
    if !list_m3u(&pl).is_empty() {
        out.push(("☰ Playlists".to_string(), pl));
    }
    // Windows: os outros discos e pendrives são as letras (D:, E:...); o C: é o do Windows.
    #[cfg(windows)]
    for c in b'D'..=b'Z' {
        let d = PathBuf::from(format!("{}:\\", c as char));
        if d.is_dir() {
            out.push((format!("💾 {}:", c as char), d));
        }
    }
    // Android: pendrives e cartões aparecem em /storage/<id> ("emulated" e "self" são a memória
    // interna do Android). As pastas Music e Download ficam de fora: na central só entram as
    // músicas internas do DJ OS e o pendrive/HD.
    #[cfg(target_os = "android")]
    {
        for d in list_dirs(Path::new("/storage")).into_iter().filter(|d| d.file_name().is_some_and(|n| n != "emulated" && n != "self")) {
            let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out.push((format!("💾 {name}"), d));
        }
    }
    let user = std::env::var("USER").unwrap_or_default();
    for base in [PathBuf::from("/media").join(&user), PathBuf::from("/run/media").join(&user)] {
        // Só pendrives montados de verdade: uma pasta que sobrou de uma montagem que falhou
        // apareceria vazia.
        for d in list_dirs(&base).into_iter().filter(|d| is_mountpoint(d)) {
            let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            out.push((format!("💾 {name}"), d));
        }
    }
    for local in ["Música", "Music"] {
        let p = home().join(local);
        if p.is_dir() {
            out.push((format!("🏠 {local}"), p));
        }
    }
    out
}

/// A pasta é o começo de outro disco (está num dispositivo diferente da pasta de cima)?
#[cfg(unix)]
fn is_mountpoint(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(p), p.parent().map(std::fs::metadata)) {
        (Ok(m), Some(Ok(parent))) => m.dev() != parent.dev(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_mountpoint(_p: &Path) -> bool {
    false
}

/// Varre as unidades em segundo plano e preenche o índice de busca.
fn scan_index(index: Arc<Mutex<Index>>, roots: Vec<PathBuf>, gen: Arc<AtomicU64>, my_gen: u64) {
    std::thread::Builder::new()
        .name("indice".into())
        .spawn(move || {
            // Ler o HD inteiro (milhares de músicas) não atrapalha o som.
            crate::import::low_priority();
            let mut entries = Vec::new();
            let mut stack: Vec<(PathBuf, usize)> = roots.into_iter().map(|r| (r, 0)).collect();
            while let Some((dir, depth)) = stack.pop() {
                if gen.load(Ordering::Relaxed) != my_gen || disco_saindo() {
                    return; // outra varredura começou (pendrive trocado) ou o disco está saindo
                }
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for e in rd.flatten() {
                    if disco_saindo() {
                        return;
                    }
                    let p = e.path();
                    if is_hidden(&p) {
                        continue;
                    }
                    if p.is_dir() {
                        // Pastas "records" (gravações do set) ficam fora da pesquisa e da análise.
                        // "DJOS" num disco: análises do DJ OS do PC (milhares de arquivos, sem música).
                        if depth < 12 && p.file_name().is_none_or(|n| n != "records" && n != "DJOS") {
                            stack.push((p, depth + 1));
                        }
                    } else if is_audio(&p) {
                        let t = TrackEntry::from_path(&p);
                        let key = normalize(&format!("{} {} {}", t.artist, t.title, p.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()));
                        entries.push((key, t));
                    }
                }
            }
            entries.sort_by(|a, b| a.1.artist.to_lowercase().cmp(&b.1.artist.to_lowercase()).then(a.1.title.to_lowercase().cmp(&b.1.title.to_lowercase())));
            if gen.load(Ordering::Relaxed) == my_gen {
                let mut ix = index.lock();
                ix.entries = entries.clone();
                ix.scanning = false;
                ix.versao += 1;
            }
            // Depois (a pesquisa já funciona): BPM e tom de cada música, para o "Combina com".
            // Lê só o começo da memória de cada uma, devagar.
            for (_, t) in entries.iter_mut() {
                if gen.load(Ordering::Relaxed) != my_gen {
                    return;
                }
                *t = t.clone().with_saved();
            }
            if gen.load(Ordering::Relaxed) == my_gen {
                let mut ix = index.lock();
                ix.entries = entries;
                ix.versao += 1;
            }
        })
        .expect("thread do índice");
}

pub struct Library {
    pub folders: Vec<Node>,
    pub folder_sel: usize,
    pub tracks: Vec<TrackEntry>,
    pub track_sel: usize,
    tracks_for: Option<(NodeKind, PathBuf)>,
    pub focus: Focus,
    pub prepare: Vec<TrackEntry>,
    pub prepare_sel: usize,
    /// Última pesquisa: termo e resultados.
    pub results: Option<(String, Vec<TrackEntry>)>,
    pub index: Arc<Mutex<Index>>,
    /// Sobe a cada música analisada em segundo plano (para atualizar o BPM da lista).
    pub analyzed: Arc<AtomicU64>,
    analyzed_seen: u64,
    scan_gen: Arc<AtomicU64>,
    last_check: Instant,
    sources_sig: Vec<PathBuf>,
    /// Conferência das unidades feita por trás (a cada 2 s).
    /// Quando chegou o aviso de disco saindo (se o disco não saiu, o índice volta depois).
    saindo_desde: Option<Instant>,
    fontes_rx: Option<std::sync::mpsc::Receiver<Vec<(String, PathBuf)>>>,
    /// Músicas da pasta aberta que o disco ainda não entregou (ficou para depois de `com_prazo`).
    lista_rx: Option<((NodeKind, PathBuf), std::sync::mpsc::Receiver<Vec<TrackEntry>>)>,
    /// Músicas tocadas nesta noite (em ordem) e o conjunto para marcar com ✓ nas listas.
    pub history: Vec<TrackEntry>,
    pub played: std::collections::HashSet<PathBuf>,
    /// Sobe cada vez que as unidades são relidas (pendrive entrou/saiu, cópia terminou, apagou).
    pub generation: u64,
    /// "Combina com o deck N": a lista e o que ela usou como referência.
    pub combina: Vec<TrackEntry>,
    combina_ref: Option<Referencia>,
    /// Quando e com qual versão do índice a lista do "Combina com" foi feita.
    combina_em: Instant,
    combina_ix: u64,
    /// As músicas da pasta aberta antes do filtro (trocar o filtro não relê a pasta).
    tracks_base: Vec<TrackEntry>,
    /// Filtro da lista de músicas (índice em FILTROS).
    pub filtro: usize,
    /// Ordem escolhida tocando no título da coluna: coluna e se é do maior para o menor.
    /// `None`: a ordem da própria pasta (número da faixa, playlist, mais recente em cima...).
    pub ordem: Option<(Coluna, bool)>,
    /// BPM e tom das músicas da lista, lidos por trás: (caminho, BPM, tom guardado).
    bpm_rx: Option<std::sync::mpsc::Receiver<Vec<(PathBuf, f64, u8)>>>,
    /// Sobe a cada lista nova (a leitura da lista anterior para).
    bpm_gen: Arc<AtomicU64>,
    /// Última vez que a análise automática pediu para reler o BPM da lista.
    bpm_relido: Instant,
}

/// Colunas da lista de músicas que ordenam (tocar no título).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coluna {
    Numero,
    Nome,
    Bpm,
    Tom,
}

impl Coluna {
    pub fn nome(self) -> &'static str {
        match self {
            Coluna::Numero => "Nº",
            Coluna::Nome => "NOME",
            Coluna::Bpm => "BPM",
            Coluna::Tom => "TOM",
        }
    }
}

/// Filtros da lista de músicas.
pub const FILTROS: [&str; 4] = ["TODAS", "NÃO TOCADAS", "BPM DO QUE TOCA", "TOM QUE COMBINA"];

/// Playlists (.m3u, .m3u8) de uma pasta.
fn list_m3u(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|f| f.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "m3u" | "m3u8")) && !is_hidden(f) && f.is_file()).collect())
        .unwrap_or_default();
    v.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    v
}

/// Músicas de uma playlist .m3u/.m3u8: caminho relativo à playlist ou absoluto. Playlist feita
/// no Windows (`D:\Funk\a.mp3`) ou em outro computador: procura pelo mesmo caminho a partir da
/// pasta da playlist (tirando a letra do disco e as pastas de cima, uma a uma).
pub fn ler_m3u(f: &Path) -> Vec<PathBuf> {
    let Ok(bytes) = std::fs::read(f) else { return Vec::new() };
    let texto = String::from_utf8_lossy(&bytes);
    let base = f.parent().unwrap_or(Path::new("."));
    texto
        .lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let l = l.strip_prefix("file://").unwrap_or(l).replace('\\', "/");
            let p = Path::new(&l);
            if p.is_absolute() && p.is_file() {
                return Some(p.to_path_buf());
            }
            // Sem a letra do disco (D:/...) e tentando a partir de cada pasta de cima.
            let sem_letra = if l.len() > 2 && l.as_bytes()[1] == b':' { &l[2..] } else { &l[..] };
            let partes: Vec<&str> = sem_letra.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
            (0..partes.len()).map(|i| base.join(partes[i..].join("/"))).find(|c| c.is_file())
        })
        .filter(|p| is_audio(p))
        .collect()
}

/// Pasta das playlists salvas no aparelho.
pub fn pasta_playlists() -> PathBuf {
    crate::app::data_dir().join("playlists")
}

/// O que está tocando no ar (referência do "Combina com").
#[derive(Clone, Debug, PartialEq)]
pub struct Referencia {
    pub deck: usize,
    pub path: PathBuf,
    /// BPM soando agora (com o pitch).
    pub bpm: f64,
    /// Tom soando agora (com o tom mudado).
    pub key: Option<u8>,
}

/// Músicas que combinam com a referência: BPM até 6% (ou metade/dobro) e tom compatível. Mesmo
/// tom primeiro, depois os vizinhos na roda, depois as sem tom analisado; dentro de cada grupo,
/// o BPM mais perto primeiro.
pub fn combinam<'a>(entries: impl Iterator<Item = &'a TrackEntry>, r: &Referencia) -> Vec<TrackEntry> {
    let mut v: Vec<(u8, f64, &TrackEntry)> = entries
        .filter(|t| t.path != r.path)
        .filter_map(|t| {
            let b = t.bpm.filter(|b| *b > 0.0)?;
            let dif = [1.0, 2.0, 0.5].iter().map(|m| (b * m / r.bpm - 1.0).abs()).fold(f64::MAX, f64::min);
            if dif > 0.06 {
                return None;
            }
            let grupo = match (t.key, r.key) {
                (Some(a), Some(b)) if crate::key::camelot(a) == crate::key::camelot(b) => 0,
                (Some(a), Some(b)) if crate::key::combina(a, b) => 1,
                (Some(_), Some(_)) => return None,
                _ => 2,
            };
            Some((grupo, dif, t))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    v.into_iter().take(MAX_RESULTS).map(|(_, _, t)| t.clone()).collect()
}

impl Library {
    pub fn new() -> Self {
        let mut lib = Self {
            folders: Vec::new(),
            folder_sel: 0,
            tracks: Vec::new(),
            track_sel: 0,
            tracks_for: None,
            focus: Focus::Folders,
            prepare: Vec::new(),
            prepare_sel: 0,
            results: None,
            index: Arc::new(Mutex::new(Index::default())),
            analyzed: Arc::new(AtomicU64::new(0)),
            analyzed_seen: 0,
            scan_gen: Arc::new(AtomicU64::new(0)),
            last_check: Instant::now(),
            sources_sig: Vec::new(),
            fontes_rx: None,
            saindo_desde: None,
            lista_rx: None,
            history: Vec::new(),
            played: Default::default(),
            generation: 0,
            combina: Vec::new(),
            combina_ref: None,
            combina_em: Instant::now(),
            combina_ix: 0,
            tracks_base: Vec::new(),
            filtro: 0,
            ordem: None,
            bpm_rx: None,
            bpm_gen: Arc::new(AtomicU64::new(0)),
            bpm_relido: Instant::now(),
        };
        lib.reload_sources();
        // Começa na primeira pasta de verdade (o "Combina com" fica em cima, à mão).
        lib.folder_sel = lib.folders.iter().position(|n| !n.kind.is_virtual()).unwrap_or(0);
        lib.tracks_for = None;
        lib.refresh_tracks();
        lib
    }

    fn node(name: String, path: PathBuf, depth: usize, kind: NodeKind) -> Node {
        // Raiz de disco USB: sem ler o disco (pode estar ocupado logo que entra); a seta aparece
        // e as pastas são lidas ao abrir.
        let has_children = (kind == NodeKind::Source && disco_usb(&path))
            || !kind.is_virtual() && kind != NodeKind::M3u && (!list_dirs(&path).is_empty() || !list_m3u(&path).is_empty() || crate::rekordbox::is_export(&path));
        Node { name, path, depth, kind, expanded: false, has_children }
    }

    /// Itens das playlists do rekordbox (pastas e playlists, na ordem dele).
    fn rb_nodes(root: &Path, nodes: &[crate::rekordbox::Node], depth: usize) -> Vec<Node> {
        use crate::rekordbox::Node as Rb;
        nodes
            .iter()
            .map(|n| match n {
                Rb::Folder { id, name, children } => {
                    Node { name: format!("📁 {name}"), path: root.to_path_buf(), depth, kind: NodeKind::RbFolder(*id), expanded: false, has_children: !children.is_empty() }
                }
                Rb::Playlist { id, name, tracks } => Node {
                    name: format!("☰ {name} ({})", tracks.len()),
                    path: root.to_path_buf(),
                    depth,
                    kind: NodeKind::RbPlaylist(*id),
                    expanded: false,
                    has_children: false,
                },
            })
            .collect()
    }

    /// Recria a árvore com as unidades atuais e reindexa as músicas.
    fn reload_sources(&mut self) {
        self.reload_sources_com(sources());
    }

    fn reload_sources_com(&mut self, src: Vec<(String, PathBuf)>) {
        DISCO_SAINDO.store(false, Ordering::Relaxed);
        self.saindo_desde = None;
        self.generation += 1;
        self.sources_sig = src.iter().map(|(_, p)| p.clone()).collect();
        let virtuals: Vec<Node> = self.folders.iter().filter(|n| n.kind.is_virtual()).cloned().collect();
        self.folders = virtuals.into_iter().chain(src.into_iter().map(|(n, p)| Self::node(n, p, 0, NodeKind::Source))).collect();
        self.folder_sel = self.folder_sel.min(self.folders.len().saturating_sub(1));
        self.tracks_for = None;
        self.refresh_tracks();
        let my_gen = self.scan_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.index.lock().scanning = true;
        // Gravações ficam fora da pesquisa e da análise automática (um set de horas não pode ser
        // aberto inteiro na memória só para analisar).
        let rec = crate::record::dir();
        let roots = self.sources_sig.iter().filter(|p| **p != rec).cloned().collect();
        scan_index(self.index.clone(), roots, self.scan_gen.clone(), my_gen);
    }

    /// Mostra as músicas da pasta selecionada (ou os resultados, no item da pesquisa).
    fn refresh_tracks(&mut self) {
        let Some(n) = self.folders.get(self.folder_sel) else {
            self.tracks.clear();
            self.tracks_for = None;
            return;
        };
        let key = (n.kind, n.path.clone());
        if self.tracks_for.as_ref() == Some(&key) {
            return;
        }
        self.lista_rx = None;
        let lidas = match n.kind {
            NodeKind::Search | NodeKind::History | NodeKind::Combina | NodeKind::Fila => self.node_tracks(n),
            kind => {
                let path = n.path.clone();
                match com_prazo(300, move || tracks_da_pasta(kind, &path)) {
                    Ok(v) => v,
                    Err(rx) => {
                        // O disco está demorando: a lista fica vazia e o `tick` põe as músicas
                        // quando chegarem.
                        self.lista_rx = Some((key.clone(), rx));
                        Vec::new()
                    }
                }
            }
        };
        self.tracks_base = lidas;
        self.tracks = self.lista_mostrada();
        self.track_sel = 0;
        self.tracks_for = Some(key);
        self.pedir_bpm(false);
    }

    /// Músicas que o disco entregou depois (pasta lenta).
    fn receber_lista(&mut self) {
        let Some((key, rx)) = &self.lista_rx else { return };
        match rx.try_recv() {
            Ok(v) => {
                let ainda = self.tracks_for.as_ref() == Some(key);
                self.lista_rx = None;
                if ainda {
                    self.tracks_base = v;
                    self.tracks = self.lista_mostrada();
                    self.track_sel = 0;
                    self.pedir_bpm(false);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.lista_rx = None,
        }
    }

    /// Lê por trás (prioridade baixa) o BPM e o tom guardados das músicas da lista; o `tick`
    /// preenche a lista conforme chegam. `so_faltando`: só as que ainda não têm.
    fn pedir_bpm(&mut self, so_faltando: bool) {
        let my = self.bpm_gen.fetch_add(1, Ordering::Relaxed) + 1;
        let paths: Vec<PathBuf> = self.tracks_base.iter().filter(|t| !so_faltando || t.bpm.is_none() || t.key.is_none()).map(|t| t.path.clone()).collect();
        if paths.is_empty() {
            self.bpm_rx = None;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.bpm_rx = Some(rx);
        let gen = self.bpm_gen.clone();
        let _ = std::thread::Builder::new().name("bpm-da-lista".into()).spawn(move || {
            crate::import::low_priority();
            let mut lote = Vec::new();
            let mut enviado = Instant::now();
            for p in paths {
                if gen.load(Ordering::Relaxed) != my || disco_saindo() {
                    return;
                }
                if let Some(k) = crate::store::peek(&p) {
                    lote.push((p, k.bpm, k.key));
                }
                if !lote.is_empty() && (lote.len() >= 200 || enviado.elapsed() > Duration::from_millis(150)) {
                    if tx.send(std::mem::take(&mut lote)).is_err() {
                        return;
                    }
                    enviado = Instant::now();
                }
            }
            if !lote.is_empty() {
                let _ = tx.send(lote);
            }
        });
    }

    /// Preenche o BPM e o tom que chegaram da leitura por trás.
    fn receber_bpm(&mut self) {
        let Some(rx) = &self.bpm_rx else { return };
        let mut chegou: std::collections::HashMap<PathBuf, (f64, u8)> = Default::default();
        loop {
            match rx.try_recv() {
                Ok(v) => chegou.extend(v.into_iter().map(|(p, b, k)| (p, (b, k)))),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.bpm_rx = None;
                    break;
                }
            }
        }
        if chegou.is_empty() {
            return;
        }
        for t in self.tracks_base.iter_mut().chain(self.tracks.iter_mut()) {
            if let Some(&(b, k)) = chegou.get(&t.path) {
                t.bpm = Some(b);
                t.key = crate::key::from_raw(k);
            }
        }
        // Filtro ou ordem por BPM/tom: as que chegaram agora entram no lugar certo da lista.
        if self.filtro >= 2 || matches!(self.ordem, Some((Coluna::Bpm | Coluna::Tom, _))) {
            self.refiltrar();
        }
    }

    /// Músicas de um item da árvore (pasta, pesquisa, histórico ou item do rekordbox).
    pub fn node_tracks(&self, n: &Node) -> Vec<TrackEntry> {
        match n.kind {
            NodeKind::Search => self.results.as_ref().map(|(_, r)| r.clone()).unwrap_or_default(),
            // A mais recente em cima.
            NodeKind::History => self.history.iter().rev().cloned().collect(),
            NodeKind::Combina => self.combina.clone(),
            NodeKind::Fila => self.prepare.clone(),
            _ => tracks_da_pasta(n.kind, &n.path),
        }
    }

    /// Depois de uma importação: relê as pastas (mantendo a seleção) e reindexa.
    pub fn force_reload(&mut self) {
        let sel = self.folder_sel;
        self.reload_sources();
        self.folder_sel = sel.min(self.folders.len().saturating_sub(1));
        self.tracks_for = None;
        self.refresh_tracks();
    }

    /// Música ou pasta selecionada no painel em foco (para apagar/importar).
    pub fn selected_path(&self) -> Option<PathBuf> {
        match self.focus {
            Focus::Folders => self.folders.get(self.folder_sel).filter(|n| !n.kind.is_virtual() && !n.kind.is_rekordbox() && !n.kind.is_playlist()).map(|n| n.path.clone()),
            _ => self.selected_track().map(|t| t.path),
        }
    }

    /// Chamado periodicamente: percebe pendrive/SSD conectado ou removido.
    pub fn tick(&mut self) {
        // Análise automática avançou: atualiza o BPM das músicas da lista.
        // Lido por trás e no máximo a cada 3 s (antes relia a lista inteira na hora, travando a
        // tela a cada música analisada).
        let n = self.analyzed.load(Ordering::Relaxed);
        if n != self.analyzed_seen && self.bpm_relido.elapsed() > Duration::from_secs(3) {
            self.analyzed_seen = n;
            self.bpm_relido = Instant::now();
            self.pedir_bpm(true);
        }
        self.receber_bpm();
        self.receber_lista();
        if disco_saindo() {
            match self.saindo_desde {
                None => {
                    log::info!("disco USB saindo: leitura do disco parada");
                    self.saindo_desde = Some(Instant::now());
                }
                // Avisou e o disco não saiu: volta a indexar.
                Some(t) if t.elapsed() > Duration::from_secs(15) => self.reload_sources(),
                _ => {}
            }
        }
        if let Some(rx) = &self.fontes_rx {
            match rx.try_recv() {
                Ok(src) => {
                    self.fontes_rx = None;
                    let now: Vec<PathBuf> = src.iter().map(|(_, p)| p.clone()).collect();
                    if now != self.sources_sig {
                        self.reload_sources_com(src);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.fontes_rx = None,
            }
        }
        if self.fontes_rx.is_some() || self.last_check.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_check = Instant::now();
        // Por trás: a memória do aparelho também passa pela FUSE, que fica ocupada quando um
        // disco grande entra.
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("unidades".into()).spawn(move || {
            let _ = tx.send(sources());
        }).is_ok() {
            self.fontes_rx = Some(rx);
        }
    }

    pub fn scroll(&mut self, delta: i32) {
        let step = |sel: &mut usize, len: usize| {
            if len > 0 {
                *sel = (*sel as i64 + delta as i64).clamp(0, len as i64 - 1) as usize;
            }
        };
        match self.focus {
            Focus::Folders => {
                step(&mut self.folder_sel, self.folders.len());
                self.refresh_tracks();
            }
            Focus::Tracks => step(&mut self.track_sel, self.tracks.len()),
            Focus::Prepare => step(&mut self.prepare_sel, self.prepare.len()),
        }
    }

    /// Clique numa pasta da árvore: seleciona e mostra as músicas dela.
    pub fn select_folder(&mut self, i: usize) {
        if i < self.folders.len() {
            self.folder_sel = i;
            self.focus = Focus::Folders;
            self.refresh_tracks();
        }
    }

    /// Clique numa música da lista.
    pub fn select_track(&mut self, i: usize) {
        if i < self.tracks.len() {
            self.track_sel = i;
            self.focus = Focus::Tracks;
        }
    }

    /// Apertar o BROWSE: entra na lista de músicas da pasta; apertar de novo volta para as pastas.
    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            Focus::Folders => Focus::Tracks,
            _ => Focus::Folders,
        };
    }

    pub fn focus_prepare(&mut self) {
        self.focus = Focus::Prepare;
    }

    /// O que tem dentro de uma pasta da árvore: subpastas (e, num pendrive do rekordbox, o item
    /// das playlists dele) ou as pastas e playlists do rekordbox.
    pub fn children(n: &Node) -> Vec<Node> {
        match n.kind {
            NodeKind::RbRoot => crate::rekordbox::library(&n.path).map_or(Vec::new(), |l| Self::rb_nodes(&n.path, &l.playlists, n.depth + 1)),
            NodeKind::RbFolder(id) => match crate::rekordbox::library(&n.path).as_deref().and_then(|l| l.node(id)) {
                Some(crate::rekordbox::Node::Folder { children, .. }) => Self::rb_nodes(&n.path, children, n.depth + 1),
                _ => Vec::new(),
            },
            _ => {
                // Pendrive do rekordbox: as playlists dele em primeiro.
                let rb = crate::rekordbox::library(&n.path).map(|l| Node {
                    name: format!("📀 rekordbox ({} músicas)", l.tracks.len()),
                    path: n.path.clone(),
                    depth: n.depth + 1,
                    kind: NodeKind::RbRoot,
                    expanded: false,
                    has_children: !l.playlists.is_empty(),
                });
                rb.into_iter()
                    .chain(list_m3u(&n.path).into_iter().map(|f| {
                        let name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        Node { name: format!("☰ {name}"), path: f, depth: n.depth + 1, kind: NodeKind::M3u, expanded: false, has_children: false }
                    }))
                    .chain(list_dirs(&n.path).into_iter().map(|d| {
                        let name = d.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        Self::node(name, d, n.depth + 1, NodeKind::Dir)
                    }))
                    .collect()
            }
        }
    }

    /// LOAD numa pasta: abre/fecha as subpastas na árvore; sem subpastas, entra nas músicas.
    pub fn open_selected(&mut self) {
        let i = self.folder_sel;
        let Some(n) = self.folders.get(i).cloned() else { return };
        if !n.has_children {
            self.focus = Focus::Tracks;
            return;
        }
        if n.expanded {
            let end = (i + 1..self.folders.len()).find(|&j| self.folders[j].depth <= n.depth).unwrap_or(self.folders.len());
            self.folders.drain(i + 1..end);
            self.folders[i].expanded = false;
        } else {
            // Disco ocupado: não abre agora (tocar de novo depois), mas a tela não trava.
            let alvo = n.clone();
            let Ok(children) = com_prazo(1500, move || Self::children(&alvo)) else { return };
            self.folders.splice(i + 1..i + 1, children);
            self.folders[i].expanded = true;
        }
    }

    /// Abre a árvore até `target` e seleciona essa pasta (se ela existir na árvore).
    pub fn reveal(&mut self, target: &Path) {
        for _ in 0..32 {
            let Some(i) = self
                .folders
                .iter()
                .enumerate()
                .filter(|(_, n)| !n.kind.is_virtual() && !n.kind.is_rekordbox() && !n.path.as_os_str().is_empty() && target.starts_with(&n.path))
                .max_by_key(|(_, n)| n.depth)
                .map(|(i, _)| i)
            else {
                return;
            };
            self.folder_sel = i;
            self.focus = Focus::Folders;
            self.tracks_for = None;
            self.refresh_tracks();
            let n = &self.folders[i];
            if n.path == target || n.expanded || !n.has_children {
                return;
            }
            self.open_selected();
            if !self.folders[i].expanded {
                return; // o disco não respondeu a tempo
            }
        }
    }

    /// Aplica o filtro da lista (não tocadas, BPM ou tom do que toca no ar).
    fn filtrar(&self, v: &[TrackEntry]) -> Vec<TrackEntry> {
        let r = self.combina_ref.as_ref();
        let passa = |t: &&TrackEntry| match (self.filtro, r) {
            (1, _) => !self.played.contains(&t.path),
            (2, Some(r)) => t.bpm.is_some_and(|b| [1.0, 2.0, 0.5].iter().any(|m| (b * m / r.bpm - 1.0).abs() <= 0.06)),
            (3, Some(Referencia { key: Some(k), .. })) => t.key.is_some_and(|x| crate::key::combina(x, *k)),
            _ => true,
        };
        let mut v: Vec<TrackEntry> = v.iter().filter(passa).cloned().collect();
        self.ordenar(&mut v);
        v
    }

    /// Ordem escolhida no título da coluna. Sem número, BPM ou tom ficam sempre no fim.
    fn ordenar(&self, v: &mut [TrackEntry]) {
        use std::cmp::Ordering as O;
        let Some((col, desc)) = self.ordem else { return };
        let dir = |o: O| if desc { o.reverse() } else { o };
        let opt = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) => dir(a.total_cmp(&b)),
            (Some(_), None) => O::Less,
            (None, Some(_)) => O::Greater,
            (None, None) => O::Equal,
        };
        let nome = |t: &TrackEntry| normalize(&format!("{} {}", t.title, t.artist));
        let tom = |t: &TrackEntry| t.key.map(|k| {
            let (n, l) = crate::key::camelot(k);
            n as f64 * 2.0 + if l == 'B' { 1.0 } else { 0.0 }
        });
        v.sort_by(|a, b| {
            let o = match col {
                Coluna::Numero => opt(a.num.map(f64::from), b.num.map(f64::from)),
                Coluna::Nome => dir(nome(a).cmp(&nome(b))),
                Coluna::Bpm => opt(a.bpm, b.bpm),
                Coluna::Tom => opt(tom(a), tom(b)),
            };
            o.then_with(|| nome(a).cmp(&nome(b)))
        });
    }

    /// A lista que aparece: a da pasta com o filtro e a ordem escolhidos. A fila aparece sempre
    /// inteira e na ordem dela (é a ordem em que o automix toca).
    fn lista_mostrada(&self) -> Vec<TrackEntry> {
        if self.fila_aberta() {
            return self.tracks_base.clone();
        }
        self.filtrar(&self.tracks_base)
    }

    /// O item "Automix · fila" está aberto na lista?
    pub fn fila_aberta(&self) -> bool {
        self.folders.get(self.folder_sel).is_some_and(|n| n.kind == NodeKind::Fila)
    }

    /// Item "Automix · fila" no topo da árvore: aparece com o automix ligado ou com música na
    /// fila, e some quando os dois acabam. Aberto, acompanha a fila (o automix tira a música que
    /// vai tocar). Chamado a cada quadro.
    pub fn atualizar_fila(&mut self, automix: bool) {
        let quer = automix || !self.prepare.is_empty();
        let filas = self.folders.iter().filter(|n| n.kind == NodeKind::Fila).count();
        let certo = if quer { filas == 1 && self.folders.first().is_some_and(|n| n.kind == NodeKind::Fila) } else { filas == 0 };
        if !certo {
            // Um item só, sempre no topo (antes, a pesquisa entrava em cima e ele se duplicava).
            let sel_fila = self.fila_aberta();
            let acima = self.folders.iter().take(self.folder_sel).filter(|n| n.kind == NodeKind::Fila).count();
            let sel = self.folder_sel - acima;
            self.folders.retain(|n| n.kind != NodeKind::Fila);
            if quer {
                let vazio = self.folders.is_empty();
                self.folders.insert(0, Node { name: String::new(), path: PathBuf::new(), depth: 0, kind: NodeKind::Fila, expanded: false, has_children: false });
                self.folder_sel = if sel_fila || vazio { 0 } else { sel + 1 };
            } else if sel_fila {
                self.folder_sel = self.folders.iter().position(|n| !n.kind.is_virtual()).unwrap_or(0);
                self.tracks_for = None;
                self.refresh_tracks();
            } else {
                self.folder_sel = sel.min(self.folders.len().saturating_sub(1));
            }
        }
        if let Some(n) = self.folders.first_mut().filter(|n| n.kind == NodeKind::Fila) {
            let nome = format!("▶ Automix · fila ({})", self.prepare.len());
            if n.name != nome {
                n.name = nome;
            }
        }
        if self.fila_aberta() {
            let mudou = self.tracks_base.len() != self.prepare.len() || self.tracks_base.iter().zip(&self.prepare).any(|(a, b)| a.path != b.path);
            if mudou {
                let sel = self.tracks.get(self.track_sel).map(|t| t.path.clone());
                self.tracks_base = self.prepare.clone();
                self.tracks = self.tracks_base.clone();
                self.track_sel = sel.and_then(|p| self.tracks.iter().position(|t| t.path == p)).unwrap_or(0).min(self.tracks.len().saturating_sub(1));
            }
        }
    }

    /// Tira da fila a música selecionada na lista da fila aberta; devolve o nome.
    pub fn tirar_selecionada_da_fila(&mut self) -> Option<String> {
        let path = self.tracks.get(self.track_sel).filter(|_| self.fila_aberta())?.path.clone();
        let i = self.prepare.iter().position(|t| t.path == path)?;
        Some(self.prepare.remove(i).title)
    }

    /// Muda a música de lugar na fila (para a posição `para`); com a fila aberta, ela fica
    /// selecionada no lugar novo. `false` se não estava na fila ou não mudou.
    pub fn mover_na_fila(&mut self, path: &Path, para: usize) -> bool {
        let Some(de) = self.prepare.iter().position(|t| t.path == path) else { return false };
        let para = para.min(self.prepare.len() - 1);
        if de == para {
            return false;
        }
        let t = self.prepare.remove(de);
        self.prepare.insert(para, t);
        if self.fila_aberta() {
            self.tracks_base = self.prepare.clone();
            self.tracks = self.tracks_base.clone();
            self.track_sel = para;
        }
        true
    }

    /// Abre o item da fila (SHIFT + girar o BROWSE); `false` se ele não está na árvore.
    pub fn abrir_fila(&mut self) -> bool {
        let Some(i) = self.folders.iter().position(|n| n.kind == NodeKind::Fila) else { return false };
        if self.folder_sel != i || self.focus != Focus::Tracks {
            self.select_folder(i);
            self.open_selected();
            self.focus = Focus::Tracks;
        }
        true
    }

    /// Toque no título da coluna: do menor para o maior, depois do maior para o menor, depois
    /// volta para a ordem da pasta. Devolve o aviso para a tela.
    pub fn ordenar_por(&mut self, c: Coluna) -> String {
        self.ordem = match self.ordem {
            Some((x, false)) if x == c => Some((c, true)),
            Some((x, true)) if x == c => None,
            _ => Some((c, false)),
        };
        self.refiltrar();
        match self.ordem {
            Some((c, false)) => format!("Ordem: {} (menor → maior)", c.nome()),
            Some((c, true)) => format!("Ordem: {} (maior → menor)", c.nome()),
            None => "Ordem da pasta".into(),
        }
    }

    /// Refaz a lista mostrada (filtro ou "Combina com" mudou) sem reler a pasta e sem tirar a
    /// seleção da música em que ela estava.
    fn refiltrar(&mut self) {
        let sel = self.tracks.get(self.track_sel).map(|t| t.path.clone());
        if self.folders.get(self.folder_sel).is_some_and(|n| n.kind == NodeKind::Combina) {
            self.tracks_base = self.combina.clone();
        }
        self.tracks = self.lista_mostrada();
        self.track_sel = sel.and_then(|p| self.tracks.iter().position(|t| t.path == p)).unwrap_or(0).min(self.tracks.len().saturating_sub(1));
    }

    /// Próximo filtro da lista; devolve o nome dele.
    pub fn proximo_filtro(&mut self) -> &'static str {
        self.filtro = (self.filtro + 1) % FILTROS.len();
        self.refiltrar();
        FILTROS[self.filtro]
    }

    /// Salva a fila (SHIFT + LOAD) como playlist em ~/DJOS/playlists; devolve o nome.
    pub fn salvar_fila(&mut self) -> Result<String, String> {
        if self.prepare.is_empty() {
            return Err("A fila está vazia: ponha músicas com SHIFT + LOAD".into());
        }
        let dir = pasta_playlists();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let nome = format!("Playlist {}", chrono::Local::now().format("%Y-%m-%d %Hh%M"));
        let mut texto = String::from("#EXTM3U\n");
        for t in &self.prepare {
            texto.push_str(&format!("#EXTINF:-1,{} - {}\n{}\n", t.artist, t.title, t.path.display()));
        }
        std::fs::write(dir.join(format!("{nome}.m3u8")), texto).map_err(|e| e.to_string())?;
        self.force_reload();
        Ok(nome)
    }

    /// Atualiza o "Combina com o deck N" (chamado sempre; só refaz a lista quando a referência
    /// muda: outra música no ar, outro tom, ou o BPM mudou mais de 0,5).
    pub fn atualizar_combina(&mut self, r: Option<Referencia>) {
        let igual = match (&self.combina_ref, &r) {
            (Some(a), Some(b)) => a.deck == b.deck && a.path == b.path && a.key == b.key && (a.bpm - b.bpm).abs() < 0.5,
            (None, None) => true,
            _ => false,
        };
        let ix_mudou = r.is_some() && self.index.lock().versao != self.combina_ix;
        // No máximo uma vez por segundo: mexer no pitch, segurar o CUE ou um hot cue muda a
        // referência várias vezes seguidas, e refazer a lista a cada uma atrasaria a controladora.
        if (igual && !ix_mudou) || self.combina_em.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.combina_em = Instant::now();
        let (lista, nome) = match &r {
            Some(r) => {
                // Filtra direto no índice (só as que combinam são copiadas).
                let ix = self.index.lock();
                self.combina_ix = ix.versao;
                let l = combinam(ix.entries.iter().map(|(_, t)| t), r);
                let n = format!("♪ Combina com o deck {} ({})", r.deck + 1, l.len());
                (l, n)
            }
            None => (Vec::new(), "♪ Combina com o que toca".to_string()),
        };
        self.combina = lista;
        self.combina_ref = r;
        if let Some(n) = self.folders.iter_mut().find(|n| n.kind == NodeKind::Combina) {
            n.name = nome;
        }
        // A pasta "Combina" aberta ou o filtro pelo BPM/tom do que toca: a lista muda junto.
        if self.filtro >= 2 || self.folders.get(self.folder_sel).is_some_and(|n| n.kind == NodeKind::Combina) {
            self.refiltrar();
        }
    }

    /// Uma música tocou (entra nas "Tocadas hoje" e ganha o ✓ nas listas).
    pub fn add_played(&mut self, entry: TrackEntry) {
        self.played.insert(entry.path.clone());
        self.history.push(entry.with_saved());
        let label = format!("🕘 Tocadas hoje ({})", self.history.len());
        match self.folders.iter_mut().find(|n| n.kind == NodeKind::History) {
            Some(n) => n.name = label,
            None => {
                // Logo depois da pesquisa (se houver), antes das unidades.
                let at = self.folders.iter().take_while(|n| matches!(n.kind, NodeKind::Fila | NodeKind::Search)).count();
                self.folders.insert(at, Node { name: label, path: PathBuf::new(), depth: 0, kind: NodeKind::History, expanded: false, has_children: false });
                if self.folder_sel >= at && self.folders.len() > 1 {
                    self.folder_sel += 1;
                }
            }
        }
        if self.folders.get(self.folder_sel).is_some_and(|n| n.kind == NodeKind::History) {
            self.tracks_for = None;
            self.refresh_tracks();
        }
    }

    /// Música que o LOAD deve carregar, conforme o painel em foco.
    pub fn selected_track(&self) -> Option<TrackEntry> {
        match self.focus {
            Focus::Prepare => self.prepare.get(self.prepare_sel).cloned(),
            _ => self.tracks.get(self.track_sel).cloned(),
        }
    }

    pub fn add_selected_to_prepare(&mut self) -> Option<String> {
        let t = self.tracks.get(self.track_sel)?.clone();
        self.add_to_prepare(t)
    }

    /// Tira da fila a música selecionada nela; devolve o nome. Fila vazia: o foco volta para as
    /// músicas (a coluna da fila some).
    pub fn tirar_da_fila(&mut self) -> Option<String> {
        if self.focus != Focus::Prepare || self.prepare_sel >= self.prepare.len() {
            return None;
        }
        let t = self.prepare.remove(self.prepare_sel);
        self.prepare_sel = self.prepare_sel.min(self.prepare.len().saturating_sub(1));
        if self.prepare.is_empty() {
            self.focus = Focus::Tracks;
        }
        Some(t.title)
    }

    /// Esvazia a fila; devolve quantas músicas saíram.
    pub fn limpar_fila(&mut self) -> usize {
        let n = self.prepare.len();
        self.prepare.clear();
        self.prepare_sel = 0;
        if self.focus == Focus::Prepare {
            self.focus = Focus::Tracks;
        }
        n
    }

    /// Fila oculta: o foco não pode ficar nela (a coluna não aparece).
    pub fn ocultar_fila(&mut self) {
        if self.focus == Focus::Prepare {
            self.focus = Focus::Tracks;
        }
    }

    /// Todas as músicas de um item da árvore: a pasta com as de dentro (subpastas também), ou a
    /// lista do item (playlist, pesquisa, tocadas...).
    pub fn musicas_do_item(&self, i: usize) -> Vec<TrackEntry> {
        let Some(n) = self.folders.get(i) else { return Vec::new() };
        if matches!(n.kind, NodeKind::Dir | NodeKind::Source) && n.path.is_dir() {
            let mut v: Vec<TrackEntry> = Vec::new();
            juntar_musicas(&n.path, &mut v, 6);
            return v;
        }
        self.node_tracks(n)
    }

    /// Põe várias músicas na fila (as que já estão ficam onde estão); devolve quantas entraram.
    pub fn add_varias(&mut self, v: Vec<TrackEntry>) -> usize {
        v.into_iter().filter_map(|t| self.add_to_prepare(t)).count()
    }

    /// Tira a música de todas as listas (depois de apagada do pendrive).
    pub fn esquecer(&mut self, path: &Path) {
        for v in [&mut self.tracks, &mut self.tracks_base, &mut self.prepare, &mut self.history, &mut self.combina] {
            v.retain(|t| t.path != path);
        }
        if let Some((_, r)) = self.results.as_mut() {
            r.retain(|t| t.path != path);
        }
        self.index.lock().entries.retain(|(_, t)| t.path != path);
        self.played.remove(path);
        self.track_sel = self.track_sel.min(self.tracks.len().saturating_sub(1));
        self.prepare_sel = self.prepare_sel.min(self.prepare.len().saturating_sub(1));
    }

    /// Depois de copiar para a memória interna ou tirar de lá: põe/tira da pesquisa, refaz o
    /// galho da memória interna na árvore (sem fechar o resto) e relê a lista aberta.
    pub fn relida_interna(&mut self, novas: &[PathBuf], tiradas: &[PathBuf]) {
        for t in tiradas {
            let dentro: Vec<PathBuf> = self.index.lock().entries.iter().filter(|(_, e)| e.path.starts_with(t)).map(|(_, e)| e.path.clone()).collect();
            for p in dentro.iter().chain(std::iter::once(t)) {
                self.esquecer(p);
            }
        }
        {
            let mut ix = self.index.lock();
            for p in novas {
                if ix.entries.iter().any(|(_, e)| e.path == *p) {
                    continue;
                }
                let t = TrackEntry::from_path(p);
                let key = normalize(&format!("{} {} {}", t.artist, t.title, p.file_stem().map(|s| s.to_string_lossy()).unwrap_or_default()));
                ix.entries.push((key, t));
            }
            ix.versao += 1;
        }
        let raiz = crate::interna::pasta();
        let sel = self.folders.get(self.folder_sel).map(|n| (n.kind, n.path.clone()));
        if let Some(i) = self.folders.iter().position(|n| n.kind == NodeKind::Source && n.path == raiz) {
            let aberto = self.folders[i].expanded;
            let fim = (i + 1..self.folders.len()).find(|&j| self.folders[j].depth <= self.folders[i].depth).unwrap_or(self.folders.len());
            // Lembra quais subpastas estavam abertas para abrir de novo.
            let abertas: Vec<PathBuf> = self.folders[i + 1..fim].iter().filter(|n| n.expanded).map(|n| n.path.clone()).collect();
            self.folders.drain(i + 1..fim);
            let (nome, depth) = (self.folders[i].name.clone(), self.folders[i].depth);
            self.folders[i] = Self::node(nome, raiz.clone(), depth, NodeKind::Source);
            if aberto && self.folders[i].has_children {
                let mut j = i;
                let mut fim = i + 1;
                while j < fim {
                    let n = self.folders[j].clone();
                    if j == i || (abertas.contains(&n.path) && n.has_children) {
                        let filhos = Self::children(&n);
                        fim += filhos.len();
                        self.folders.splice(j + 1..j + 1, filhos);
                        self.folders[j].expanded = true;
                    }
                    j += 1;
                }
            }
        }
        // A pasta selecionada pode ter sumido (tirada): volta para a memória interna.
        self.folder_sel = sel
            .and_then(|(k, p)| self.folders.iter().position(|n| n.kind == k && n.path == p))
            .or_else(|| self.folders.iter().position(|n| n.path == raiz))
            .unwrap_or(0);
        self.tracks_for = None;
        self.refresh_tracks();
    }

    /// Coloca a música na fila ("Preparar"), se ainda não estiver; devolve o nome.
    pub fn add_to_prepare(&mut self, t: TrackEntry) -> Option<String> {
        if self.prepare.iter().any(|p| p.path == t.path) {
            return None;
        }
        let name = t.title.clone();
        self.prepare.push(t);
        Some(name)
    }

    /// Quantas músicas a busca acharia (para mostrar enquanto digita).
    pub fn count_matches(&self, query: &str) -> usize {
        let words = query_words(query);
        self.index.lock().entries.iter().filter(|(k, _)| matches(k, &words)).count()
    }

    /// Pesquisa em todas as unidades. Os resultados viram o item "🔍" no topo da árvore,
    /// selecionado, com o foco na lista de músicas.
    pub fn search(&mut self, query: &str) -> usize {
        let words = query_words(query);
        let found: Vec<TrackEntry> =
            self.index.lock().entries.iter().filter(|(k, _)| matches(k, &words)).take(MAX_RESULTS).map(|(_, t)| t.clone()).collect();
        let n = found.len();
        self.results = Some((query.trim().to_string(), found));
        self.folders.retain(|f| f.kind != NodeKind::Search);
        let label = format!("🔍 {} ({n})", query.trim());
        // Logo abaixo da fila do automix, que fica sempre no topo.
        let at = self.folders.iter().take_while(|n| n.kind == NodeKind::Fila).count();
        self.folders.insert(at, Node { name: label, path: PathBuf::new(), depth: 0, kind: NodeKind::Search, expanded: false, has_children: false });
        self.folder_sel = at;
        self.tracks_for = None;
        self.refresh_tracks();
        self.focus = Focus::Tracks;
        n
    }

    #[cfg(test)]
    pub fn with_roots(roots: Vec<PathBuf>) -> Self {
        let mut lib = Self::new();
        lib.folders = roots
            .iter()
            .map(|p| Self::node(p.file_name().unwrap().to_string_lossy().to_string(), p.clone(), 0, NodeKind::Source))
            .collect();
        lib.folder_sel = 0;
        lib.tracks_for = None;
        lib.refresh_tracks();
        let my_gen = lib.scan_gen.fetch_add(1, Ordering::Relaxed) + 1;
        lib.index.lock().scanning = true;
        scan_index(lib.index.clone(), roots, lib.scan_gen.clone(), my_gen);
        lib
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pasta de teste própria de cada teste (eles rodam ao mesmo tempo).
    fn fixture(nome: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("dj-os-lib-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (dir, files) in [
            ("Funk", vec!["MC Kevin O Chris - Évoluiu.mp3", "DJ Ávila - Batidão.mp3"]),
            ("Funk/Antigas", vec!["MC Créu - Dança.wav"]),
            ("House", vec!["Artista - Noite Longa.flac", "capa.jpg"]),
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            for f in files {
                std::fs::write(base.join(dir).join(f), b"x").unwrap();
            }
        }
        base
    }

    fn wait_index(lib: &Library) {
        for _ in 0..200 {
            if !lib.index.lock().scanning {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("índice não terminou");
    }

    #[test]
    fn fila_muda_de_lugar_e_limpa() {
        let mut lib = Library::with_roots(vec![]);
        for n in ["a", "b", "c", "d"] {
            lib.add_to_prepare(TrackEntry::from_path(Path::new(&format!("/x/{n}.mp3"))));
        }
        lib.atualizar_fila(true);
        assert!(lib.abrir_fila());
        lib.atualizar_fila(true);
        let nomes = |l: &Library| l.prepare.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        assert!(lib.mover_na_fila(Path::new("/x/d.mp3"), 0), "arrastou a última para o topo");
        assert_eq!(nomes(&lib), ["d", "a", "b", "c"]);
        assert_eq!(lib.tracks[lib.track_sel].title, "d", "a que mudou fica selecionada");
        assert!(lib.mover_na_fila(Path::new("/x/a.mp3"), 99), "para baixo além do fim vai para o fim");
        assert_eq!(nomes(&lib), ["d", "b", "c", "a"]);
        assert!(!lib.mover_na_fila(Path::new("/x/d.mp3"), 0), "mesmo lugar não muda");
        assert!(!lib.mover_na_fila(Path::new("/x/z.mp3"), 0), "fora da fila não mexe");
        // Pesquisa entra abaixo da fila (antes ela empurrava e a fila se duplicava).
        for q in ["a", "b", "c"] {
            lib.search(q);
            lib.atualizar_fila(true);
        }
        assert_eq!(lib.folders.iter().filter(|n| n.kind == NodeKind::Fila).count(), 1, "uma fila só");
        assert_eq!(lib.folders[0].kind, NodeKind::Fila);
        assert_eq!(lib.folders[lib.folder_sel].kind, NodeKind::Search, "a pesquisa fica selecionada");
        // Fila repetida que já esteja na árvore (de antes da correção) vira uma só, no topo.
        let dup = lib.folders[0].clone();
        lib.folders.insert(2, dup);
        lib.atualizar_fila(true);
        assert_eq!(lib.folders.iter().filter(|n| n.kind == NodeKind::Fila).count(), 1);
        assert_eq!(lib.folders[lib.folder_sel].kind, NodeKind::Search, "seleção não pula");
        assert!(lib.abrir_fila());
        assert_eq!(lib.limpar_fila(), 4);
        assert!(lib.prepare.is_empty());
        lib.atualizar_fila(false);
        assert!(!lib.folders.iter().any(|n| n.kind == NodeKind::Fila), "fila vazia sem automix some da árvore");
    }

    #[test]
    fn ordem_da_playlist_baixada_e_titulo_da_coluna() {
        let base = std::env::temp_dir().join(format!("dj-os-lib-ordem-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        for f in ["02 - Zeca - Bom Dia.mp3", "10 - Ana - Noite.mp3", "01 - Bia - Tarde.mp3", "Sem Numero - Musica.mp3", "sub/03 - Caio - Sub.mp3"] {
            std::fs::write(base.join(f), b"x").unwrap();
        }
        let nums = |v: &[TrackEntry]| v.iter().map(|t| t.num).collect::<Vec<_>>();
        let v = list_tracks(&base);
        assert_eq!(nums(&v), [Some(1), Some(2), Some(10), None], "na ordem do número, sem número no fim");
        assert_eq!(numero_da_faixa(Path::new("2024 hits.mp3")), None, "ano não é número de faixa");

        let mut lib = Library::with_roots(vec![]);
        lib.tracks_base = v;
        lib.tracks_base[0].bpm = Some(130.0);
        lib.tracks_base[1].bpm = Some(90.0);
        lib.tracks_base[2].bpm = Some(150.0);
        assert!(lib.ordenar_por(Coluna::Bpm).contains("menor"));
        assert_eq!(lib.tracks.iter().map(|t| t.bpm).collect::<Vec<_>>(), [Some(90.0), Some(130.0), Some(150.0), None]);
        assert!(lib.ordenar_por(Coluna::Bpm).contains("maior → menor"));
        assert_eq!(lib.tracks[0].bpm, Some(150.0));
        assert_eq!(lib.tracks[3].bpm, None, "sem BPM fica no fim nos dois sentidos");
        assert_eq!(lib.ordenar_por(Coluna::Bpm), "Ordem da pasta");
        assert_eq!(nums(&lib.tracks), [Some(1), Some(2), Some(10), None]);

        let mut todas = Vec::new();
        juntar_musicas(&base, &mut todas, 6);
        assert_eq!(todas.len(), 5, "a pasta inteira leva as subpastas");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn esconde_pastas_do_android_e_do_windows() {
        let base = std::env::temp_dir().join(format!("dj-os-lib-lixo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for (dir, f) in [
            ("Android/data", "x.bin"),
            ("LOST.DIR", "1"),
            ("System Volume Information", "IndexerVolumeGuid"),
            ("Movies", "filme.mkv"),
            ("Pictures", "foto.jpg"),
            ("Capa", "capa.jpg"),
            ("Music/Funk", "MC - Som.mp3"),
            ("Sets", "set.mp3"),
        ] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
            std::fs::write(base.join(dir).join(f), b"x").unwrap();
        }
        let nomes: Vec<String> = list_dirs(&base).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(nomes, ["Music", "Sets"], "Music tem música (numa subpasta), então fica");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn playlist_m3u_do_windows_e_do_aparelho() {
        let base = std::env::temp_dir().join(format!("dj-os-m3u-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let funk = base.join("Funk");
        std::fs::create_dir_all(&funk).unwrap();
        for f in ["a.mp3", "b.mp3"] {
            std::fs::write(funk.join(f), b"x").unwrap();
        }
        // Feita no VirtualDJ do Windows (D:\Funk\...), relativa e com uma que não existe.
        std::fs::write(base.join("Set.m3u"), "#EXTM3U\r\n#EXTINF:1,x\r\nD:\\Funk\\b.mp3\r\nFunk/a.mp3\r\nnao/existe.mp3\r\n").unwrap();
        let v = ler_m3u(&base.join("Set.m3u"));
        assert_eq!(v, vec![funk.join("b.mp3"), funk.join("a.mp3")]);
        // Aparece na árvore como playlist, antes das pastas.
        let raiz = Node { name: "x".into(), path: base.clone(), depth: 0, kind: NodeKind::Source, expanded: false, has_children: true };
        let filhos = Library::children(&raiz);
        assert_eq!(filhos[0].kind, NodeKind::M3u);
        assert_eq!(filhos[0].name, "☰ Set");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn combina_com_bpm_e_tom() {
        let e = |nome: &str, bpm: Option<f64>, key: Option<u8>| TrackEntry { bpm, key, ..TrackEntry::from_path(Path::new(&format!("/x/{nome}.mp3"))) };
        let am = 12 + 9; // Lá menor (8A)
        let lista = vec![
            e("tocando", Some(130.0), Some(am)),
            e("mesmo tom 128", Some(128.0), Some(am)),
            e("mesmo tom 130", Some(130.0), Some(am)),
            e("vizinho 9A", Some(130.0), Some(12 + 4)),
            e("tom longe", Some(130.0), Some(12 + 1)),
            e("lento demais", Some(110.0), Some(am)),
            e("meia velocidade", Some(65.0), Some(am)),
            e("sem tom", Some(131.0), None),
            e("sem analise", None, None),
        ];
        let r = Referencia { deck: 0, path: PathBuf::from("/x/tocando.mp3"), bpm: 130.0, key: Some(am) };
        let nomes: Vec<String> = combinam(lista.iter(), &r).into_iter().map(|t| t.title).collect();
        assert_eq!(nomes, ["mesmo tom 130", "meia velocidade", "mesmo tom 128", "vizinho 9A", "sem tom"]);
    }

    #[test]
    fn normaliza_acentos_e_maiusculas() {
        assert_eq!(normalize("MC Kevin - Évoluiu Ação"), "mc kevin   evoluiu acao");
        assert!(matches(&normalize("Kevin O Chris - Evoluiu"), &query_words("evoluiu KEVIN")));
        assert!(!matches(&normalize("Kevin O Chris"), &query_words("kevin creu")));
        assert!(!matches("qualquer", &query_words("   ")), "busca vazia não acha nada");
    }

    #[test]
    fn arvore_abre_e_fecha_subpastas() {
        let base = fixture("t1");
        let mut lib = Library::with_roots(vec![base.clone()]);
        assert!(lib.folders[0].has_children);
        lib.open_selected();
        let names: Vec<_> = lib.folders.iter().map(|n| n.name.clone()).collect();
        assert_eq!(names[1..], ["Funk".to_string(), "House".to_string()]);
        lib.scroll(1); // Funk
        assert_eq!(lib.tracks.len(), 2, "músicas da pasta Funk");
        lib.open_selected(); // abre Funk → Antigas
        assert_eq!(lib.folders[2].name, "Antigas");
        assert_eq!(lib.folders[2].depth, 2);
        lib.folder_sel = 0;
        lib.open_selected(); // fecha a raiz inteira
        assert_eq!(lib.folders.len(), 1);
        // Pasta sem subpastas: LOAD entra nas músicas.
        lib.open_selected();
        lib.scroll(2); // House
        lib.open_selected();
        assert_eq!(lib.focus, Focus::Tracks);
        assert_eq!(lib.tracks.len(), 1, "o .jpg não entra");
    }

    #[test]
    fn pesquisa_em_todas_as_pastas() {
        let base = fixture("t2");
        let mut lib = Library::with_roots(vec![base.clone()]);
        wait_index(&lib);
        assert_eq!(lib.count_matches("mc"), 2);
        let n = lib.search("creu danca");
        assert_eq!(n, 1, "acha na subpasta, sem acento");
        assert_eq!(lib.folders[0].kind, NodeKind::Search);
        assert_eq!(lib.focus, Focus::Tracks);
        assert_eq!(lib.selected_track().unwrap().title, "Dança");
        // Nova pesquisa substitui o item.
        lib.search("noite");
        assert_eq!(lib.folders.iter().filter(|f| f.kind == NodeKind::Search).count(), 1);
        assert_eq!(lib.tracks[0].artist, "Artista");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn pendrive_do_rekordbox_mostra_as_musicas_dele() {
        let root = std::env::temp_dir().join(format!("dj-os-rekordbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("analise/tests/rekordbox/demo/PIONEER");
        let copy = |from: &Path, to: &Path| {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(from, to).unwrap();
        };
        copy(&demo.join("rekordbox/export.pdb"), &root.join("PIONEER/rekordbox/export.pdb"));
        let album = root.join("Contents/Loopmasters/UnknownAlbum");
        std::fs::create_dir_all(&album).unwrap();
        for f in ["Demo Track 1.mp3", "Demo Track 2.mp3"] {
            std::fs::write(album.join(f), b"x").unwrap();
        }
        let mut lib = Library::with_roots(vec![root.clone()]);
        lib.open_selected();
        let names: Vec<_> = lib.folders.iter().map(|n| n.name.clone()).collect();
        assert_eq!(names[1], "📀 rekordbox (2 músicas)", "{names:?}");
        assert!(!names.iter().any(|n| n == "PIONEER"), "a pasta do rekordbox fica escondida");
        lib.scroll(1);
        assert_eq!(lib.tracks.len(), 2);
        assert_eq!((lib.tracks[0].title.as_str(), lib.tracks[0].artist.as_str()), ("Demo Track 1", "Loopmasters"));
        assert_eq!(lib.tracks[0].bpm, Some(128.0));
        assert!(lib.selected_path().is_none(), "o item do rekordbox não é uma pasta para copiar");
        lib.focus = Focus::Folders;
        lib.reveal(&album);
        assert_eq!(lib.tracks.len(), 2);
        assert_eq!(lib.tracks[1].title, "Demo Track 2", "pela pasta também vem o nome do rekordbox");
        assert_eq!(lib.tracks[1].bpm, Some(120.0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn mostra_a_pasta_copiada_abrindo_a_arvore() {
        // Pasta própria: os outros testes recriam a do fixture() ao mesmo tempo.
        let root = std::env::temp_dir().join(format!("dj-os-arvore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Funk").join("Antigas")).unwrap();
        std::fs::write(root.join("Funk").join("Antigas").join("MC Créu - Dança.wav"), b"x").unwrap();
        let mut lib = Library::with_roots(vec![root.clone()]);
        lib.reveal(&root.join("Funk").join("Antigas"));
        let n = &lib.folders[lib.folder_sel];
        assert_eq!(n.name, "Antigas");
        assert_eq!(n.depth, 2);
        assert!(lib.folders.iter().any(|f| f.name == "Funk" && f.expanded), "abriu os pais");
        assert_eq!(lib.tracks.len(), 1, "já mostra as músicas da pasta");
    }
    /// A lista da pasta aparece na hora (sem ler a memória de cada música) e o BPM e o tom chegam
    /// por trás.
    #[test]
    fn lista_aparece_na_hora_e_bpm_chega_depois() {
        let base = fixture("bpm-por-tras");
        let funk = base.join("Funk");
        let a = funk.join("MC Kevin O Chris - Évoluiu.mp3");
        let mut saved = crate::store::Saved::from_track(&crate::track::synthetic(1.0, 44100.0, 130.0, 0.0));
        saved.key = 5;
        crate::store::save(&a, &saved);
        let mut lib = Library::new();
        lib.tracks_base = list_tracks(&funk);
        assert_eq!(lib.tracks_base.len(), 2);
        assert!(lib.tracks_base.iter().all(|t| t.bpm.is_none()), "não lê a memória na hora");
        lib.tracks = lib.tracks_base.clone();
        lib.pedir_bpm(false);
        let t0 = Instant::now();
        while lib.tracks.iter().all(|t| t.bpm.is_none()) && t0.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
            lib.receber_bpm();
        }
        let ta = lib.tracks.iter().find(|t| t.path == a).unwrap();
        assert!(ta.bpm.is_some_and(|b| (b - 130.0).abs() < 0.01), "{:?}", ta.bpm);
        assert_eq!(ta.key, crate::key::from_raw(5));
        assert!(lib.tracks.iter().find(|t| t.path != a).unwrap().bpm.is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
}
