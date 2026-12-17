//! Browser em tela cheia (SHIFT + BROWSE) no estilo dos aparelhos de cabine: a mesma lógica do
//! browser de árvore (pastas à esquerda, músicas da pasta à direita, BROWSE alterna entre os dois),
//! com o fundo preto e os decks embaixo.
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────┐
//! │ BROWSE  PASTAS › NOVO › Funk                                         │
//! ├───────────────────┬──────────────────────────────────────┬─────┬─────┤
//! │ 💾 NOVO           │ ♪ Música                             │ BPM │ TOM │
//! │   📁 Funk         │ ▶ Música carregada num deck          │ 128 │ 8A  │
//! │     📁 Antigas    │                                      │     │     │
//! ├───────────────────┴──────────────────────────────────────┴─────┴─────┤
//! │ deck 1 │ deck 2 │ deck 3 │ deck 4   (tempo, BPM, tom, música inteira) │
//! └──────────────────────────────────────────────────────────────────────┘
//! ```

use super::*;
use crate::library::Focus;
use parking_lot::Mutex;
use std::path::PathBuf;

fn k_sel() -> Color32 {
    super::super::skin::atual().selecao
}
/// Seleção do lado que não está com o BROWSE (pastas ou músicas).
fn k_sel_off() -> Color32 {
    super::super::skin::atual().selecao_fraca
}

/// Primeira linha que aparece em cada lado (pastas, músicas): a lista só rola quando a seleção
/// sai da tela, para o clique do mouse não mudar de linha.
static FIRST: Mutex<(usize, usize)> = Mutex::new((0, 0));
/// Seleção do último quadro em cada lado: a lista só pula até a seleção quando ela muda (assim
/// arrastar com o dedo rola a lista sem mexer na música selecionada).
static ULTIMA_SEL: Mutex<(usize, usize)> = Mutex::new((usize::MAX, usize::MAX));
/// Sobra do arrasto com o dedo (menos de uma linha).
static ARRASTO: Mutex<f32> = Mutex::new(0.0);

fn into_view(first: &mut usize, last: &mut usize, sel: usize, rows: usize, n: usize) {
    if sel != *last {
        *last = sel;
        if sel < *first {
            *first = sel;
        } else if sel >= *first + rows {
            *first = sel + 1 - rows;
        }
    }
    *first = (*first).min(n.saturating_sub(rows));
}

/// Tela de toque: arrastar o dedo dentro de `r` rola a lista (dedo para cima, lista desce).
/// O dedo que começa em `fora` (as setas da fila) não rola.
fn arrastar(ui: &egui::Ui, r: Rect, fora: Option<Rect>, first: &mut usize, rows: usize, n: usize, row_h: f32) {
    let (down, origem, dy) = ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.delta().y));
    let mut acc = ARRASTO.lock();
    if !down || !origem.is_some_and(|o| r.contains(o) && !fora.is_some_and(|f| f.contains(o))) {
        if !down {
            *acc = 0.0;
        }
        return;
    }
    *acc -= dy;
    let passos = (*acc / row_h).trunc();
    *acc -= passos * row_h;
    if passos != 0.0 {
        *first = (*first as i64 + passos as i64).clamp(0, n.saturating_sub(rows) as i64) as usize;
    }
}

/// Música da fila sendo arrastada pelas setas: qual é e para que posição vai ao soltar.
struct Movendo {
    path: PathBuf,
    para: usize,
}
static MOVENDO: Mutex<Option<Movendo>> = Mutex::new(None);
/// Hora da última linha rolada com a música arrastada na beirada da lista.
static MOVENDO_ROLOU: Mutex<f64> = Mutex::new(0.0);

/// Setas ▲▼ da fila (desenhadas: a fonte não tem os triângulos).
fn setas(p: &Painter, r: Rect, cor: Color32) {
    let w = r.width() / 2.0;
    for (k, cima) in [(0.0, true), (1.0, false)] {
        let b = Rect::from_min_size(pos2(r.left() + k * w + 2.0, r.top()), vec2(w - 4.0, r.height()));
        p.rect_filled(b, 5.0, k_panel2());
        let c = b.center();
        let tri = if cima { vec![c + vec2(-8.0, 5.0), c + vec2(8.0, 5.0), c + vec2(0.0, -6.0)] } else { vec![c + vec2(-8.0, -5.0), c + vec2(8.0, -5.0), c + vec2(0.0, 6.0)] };
        p.add(Shape::convex_polygon(tri, cor, Stroke::NONE));
    }
}

/// Tocaram no filtro do browser (aplicado depois de desenhar, sem a trava aberta).
static FILTRO_CLICADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FECHAR_CLICADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Tocaram na lupa (abre a pesquisa com o teclado, como segurar o BROWSE).
static LUPA_CLICADA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Tocaram no título de uma coluna (ordena a lista).
static COLUNA_CLICADA: Mutex<Option<crate::library::Coluna>> = Mutex::new(None);

/// Em quem o dedo ficou segurado.
#[derive(Clone)]
enum Alvo {
    Musica(crate::library::TrackEntry),
    Pasta(usize, String),
}

/// Menu de segurar o dedo numa música ou pasta.
struct Menu {
    alvo: Alvo,
    em: egui::Pos2,
    /// O dedo que abriu o menu já saiu da tela (antes disso, soltar não fecha nem escolhe).
    soltou: bool,
    /// "Apagar" tocado uma vez (hora): o segundo toque em até 4 s apaga.
    apagar_armado: Option<f64>,
}
static MENU: Mutex<Option<Menu>> = Mutex::new(None);
/// O menu já abriu neste toque (segurar mais não abre de novo).
static SEGUROU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Músicas apagadas por trás: caminho e o resultado.
static APAGADAS: Mutex<Vec<(PathBuf, Result<(), String>)>> = Mutex::new(Vec::new());
/// Cópia para a memória interna rodando por trás: (feitas, total) e o último quarto avisado.
static COPIANDO: Mutex<Option<(usize, usize)>> = Mutex::new(None);
static COPIA_AVISO: Mutex<usize> = Mutex::new(0);
/// Cópia que acabou (o resultado) e o que foi tirado da memória interna.
static COPIADA: Mutex<Option<crate::interna::Copia>> = Mutex::new(None);
static TIRADAS: Mutex<Vec<(PathBuf, Result<(), String>)>> = Mutex::new(Vec::new());

/// Dedo segurado ~0,6 s no mesmo lugar (ou botão direito do mouse): abre o menu, uma vez por toque.
fn segurou(ui: &egui::Ui, resp: &egui::Response) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if resp.secondary_clicked() {
        return true;
    }
    let (t, inicio, origem, agora, baixo) = ui.input(|i| (i.time, i.pointer.press_start_time(), i.pointer.press_origin(), i.pointer.interact_pos(), i.pointer.any_down()));
    if !baixo {
        SEGUROU.store(false, Relaxed);
        return false;
    }
    if !resp.is_pointer_button_down_on() || SEGUROU.load(Relaxed) {
        return false;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    let parado = matches!((origem, agora), (Some(o), Some(a)) if o.distance(a) < 12.0);
    if parado && inicio.is_some_and(|s| t - s > 0.6) || resp.long_touched() {
        SEGUROU.store(true, Relaxed);
        return true;
    }
    false
}

/// Prévia da música selecionada: a análise guardada (lida por trás) e a música-inteira já
/// reduzida para a largura da faixa.
struct Previa {
    path: PathBuf,
    saved: Option<crate::store::Saved>,
    cols: Vec<[u8; 3]>,
}
static PREVIA: Mutex<Option<Previa>> = Mutex::new(None);
static PREVIA_PEDIDA: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Música inteira reduzida a `width` colunas (o maior valor de cada banda em cada coluna).
fn reduzir(low: &[u8], mid: &[u8], high: &[u8], width: usize) -> Vec<[u8; 3]> {
    let n = low.len().min(mid.len()).min(high.len());
    if n == 0 || width == 0 {
        return Vec::new();
    }
    (0..width)
        .map(|x| {
            let a = x * n / width;
            let b = ((x + 1) * n / width).max(a + 1).min(n);
            let mut c = [0u8; 3];
            for i in a..b {
                c[0] = c[0].max(low[i]);
                c[1] = c[1].max(mid[i]);
                c[2] = c[2].max(high[i]);
            }
            c
        })
        .collect()
}

/// Tons que combinam na roda Camelot: o mesmo, ±1 com a mesma letra, ou o relativo.
pub fn keys_match(a: u8, b: u8) -> bool {
    crate::key::combina(a, b)
}

/// O que o mouse fez neste quadro (aplicado depois de desenhar).
enum Click {
    Folder(usize, bool),
    Track(usize, bool),
    Deck(usize),
    /// Música da fila para outra posição (setas ou arrastar).
    Mover(PathBuf, usize),
}

impl DjOsApp {
    /// Browser em tela cheia.
    pub(in crate::ui) fn draw_navegador(&mut self, ui: &mut egui::Ui, p: &Painter, body: Rect, snap: &Snapshot, tracks: &[Option<Arc<Track>>]) {
        p.rect_filled(body.expand(8.0), 0.0, k_bg());
        let four = self.app.lock().settings.four_decks;
        let gap = 4.0;
        let top_h = 44.0;
        let decks_h = 98.0;
        let head_h = 30.0;
        let top = Rect::from_min_size(body.min, vec2(body.width(), top_h));
        let decks = Rect::from_min_max(pos2(body.left(), body.bottom() - decks_h), body.max);
        let mid = Rect::from_min_max(pos2(body.left(), top.bottom() + gap), pos2(body.right(), decks.top() - gap));
        let tree_w = (mid.width() * 0.3).clamp(260.0, 420.0);
        let tree = Rect::from_min_size(mid.min, vec2(tree_w, mid.height()));
        // A fila não tem coluna própria: é o item "Automix · fila" no topo da árvore (abre como
        // uma pasta). Foco que tenha ficado nela vai para a lista.
        {
            let mut a = self.app.lock();
            if a.lib.focus == Focus::Prepare {
                a.lib.focus = Focus::Tracks;
            }
        }
        let previa_h = if self.app.lock().settings.browser_previa { 64.0 } else { 0.0 };
        let list_all = Rect::from_min_max(pos2(tree.right() + 2.0, mid.top()), mid.max);
        let list = Rect::from_min_max(list_all.min, pos2(list_all.right(), list_all.bottom() - if previa_h > 0.0 { previa_h + 2.0 } else { 0.0 }));
        let previa_r = Rect::from_min_max(pos2(list_all.left(), list_all.bottom() - previa_h), list_all.max);
        let mut clicks = Vec::new();
        let click = |ui: &mut egui::Ui, r: Rect, id: (&str, usize)| {
            let resp = ui.interact(r, ui.id().with(id), egui::Sense::click());
            (resp.clicked(), resp.double_clicked())
        };
        let menu_aberto = MENU.lock().is_some();
        let mut abrir_menu: Option<(Alvo, egui::Pos2)> = None;

        // Quem está tocando (para o ▶ e para o tom que combina).
        let loaded: Vec<PathBuf> = tracks.iter().flatten().map(|t| t.path.clone()).collect();
        let master_key = (0..tracks.len())
            .filter(|&d| snap.decks[d].no_ar)
            .find_map(|d| tracks[d].as_ref().and_then(|t| crate::key::from_raw(t.key)));

        let a = self.app.lock();
        let lib = &a.lib;
        let s = &a.settings;
        let font_i = s.browser_font.min(2);
        let row_h = [44.0f32, 52.0, 60.0][font_i];
        let font = [17.0f32, 22.0, 26.0][font_i];
        let on_folders = lib.focus == Focus::Folders;
        let on_tracks = lib.focus == Focus::Tracks;

        // ---- barra de cima: BROWSE e a pasta aberta (com as pastas de cima) ----
        p.rect_filled(top, 0.0, k_panel());
        let t = tb(p, pos2(top.left() + 14.0, top.center().y), Align2::LEFT_CENTER, "BROWSE", 20.0, k_text());
        let mut path = Vec::new();
        if let Some(n) = lib.folders.get(lib.folder_sel) {
            let mut depth = n.depth;
            path.push(n.name.as_str());
            for f in lib.folders[..lib.folder_sel].iter().rev() {
                if f.depth < depth {
                    depth = f.depth;
                    path.push(f.name.as_str());
                }
            }
        }
        let crumb = std::iter::once("PASTAS".to_string()).chain(path.iter().rev().map(|n| plain(n).to_string())).collect::<Vec<_>>().join("  ›  ");
        // Filtro da lista (à direita); tocar troca.
        let filtro = crate::library::FILTROS[lib.filtro];
        // Tela de toque (Android): botão de fechar o browser no canto (no Linux é o BROWSE/B).
        let fechar_r = Rect::from_min_size(pos2(top.right() - 118.0, top.top() + 6.0), vec2(110.0, top_h - 12.0));
        p.rect_filled(fechar_r, 5.0, k_panel2());
        tb(p, fechar_r.center(), Align2::CENTER_CENTER, "X  FECHAR", 15.0, k_text());
        if ui.interact(fechar_r, ui.id().with("nav-fechar"), egui::Sense::click()).clicked() {
            FECHAR_CLICADO.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let fr = tb(p, pos2(fechar_r.left() - 14.0, top.center().y), Align2::RIGHT_CENTER, format!("FILTRO: {filtro}"), 14.0, if lib.filtro > 0 { k_orange() } else { k_dim() });
        if ui.interact(fr.expand(6.0), ui.id().with("filtro"), egui::Sense::click()).clicked() {
            FILTRO_CLICADO.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        // Lupa: abre a pesquisa (o mesmo que segurar o BROWSE).
        let lupa_r = Rect::from_min_max(pos2(fr.left() - 18.0 - 150.0, top.top() + 6.0), pos2(fr.left() - 18.0, top.bottom() - 6.0));
        p.rect_filled(lupa_r, 5.0, k_panel2());
        tb(p, lupa_r.center(), Align2::CENTER_CENTER, "🔍  PESQUISAR", 15.0, k_text());
        if ui.interact(lupa_r, ui.id().with("nav-lupa"), egui::Sense::click()).clicked() {
            LUPA_CLICADA.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let cp = p.with_clip_rect(Rect::from_min_max(pos2(t.right() + 14.0, top.top()), pos2(lupa_r.left() - 12.0, top.bottom())));
        tr(&cp, pos2(t.right() + 14.0, top.center().y + 1.0), Align2::LEFT_CENTER, crumb, 15.0, k_dim());

        // ---- pastas (árvore) ----
        let th = Rect::from_min_size(tree.min, vec2(tree.width(), head_h));
        p.rect_filled(th, 0.0, k_panel2());
        tr(p, pos2(th.left() + 10.0, th.center().y), Align2::LEFT_CENTER, "Pastas", 13.0, if on_folders { k_blue() } else { k_dim() });
        p.line_segment([pos2(tree.right() + 1.0, tree.top()), pos2(tree.right() + 1.0, tree.bottom())], Stroke::new(1.0_f32, k_line()));
        let tree_rows = Rect::from_min_max(pos2(tree.left(), th.bottom()), tree.max);
        let rows = (tree_rows.height() / row_h).floor().max(1.0) as usize;
        let mut first = FIRST.lock();
        let mut ultima = ULTIMA_SEL.lock();
        into_view(&mut first.0, &mut ultima.0, lib.folder_sel, rows, lib.folders.len());
        arrastar(ui, tree_rows, None, &mut first.0, rows, lib.folders.len(), row_h);
        let tp = p.with_clip_rect(tree_rows);
        for (k, i) in (first.0..(first.0 + rows).min(lib.folders.len())).enumerate() {
            let n = &lib.folders[i];
            let r = Rect::from_min_size(pos2(tree_rows.left(), tree_rows.top() + k as f32 * row_h), vec2(tree_rows.width(), row_h));
            let bg = match (i == lib.folder_sel, on_folders) {
                (true, true) => k_sel(),
                (true, false) => k_sel_off(),
                _ if k % 2 == 0 => Color32::from_rgb(24, 25, 28),
                _ => k_bg(),
            };
            tp.rect_filled(r, 0.0, bg);
            let x = r.left() + 10.0 + n.depth as f32 * 18.0;
            // Seta de abrir/fechar (só se tiver subpastas).
            if n.has_children {
                let c = pos2(x + 5.0, r.center().y);
                let tri = if n.expanded {
                    vec![c + vec2(-5.0, -3.0), c + vec2(5.0, -3.0), c + vec2(0.0, 4.0)]
                } else {
                    vec![c + vec2(-3.0, -5.0), c + vec2(4.0, 0.0), c + vec2(-3.0, 5.0)]
                };
                tp.add(Shape::convex_polygon(tri, k_dim(), Stroke::NONE));
            }
            // Unidades, pesquisa e tocadas hoje já vêm com o ícone no nome (o microfone das
            // gravações a fonte não tem: vai o de gravar).
            let (icon, name) = match n.name.split_once(' ') {
                Some((ic, rest)) if !ic.chars().next().is_some_and(char::is_alphanumeric) => (if ic == "🎙" { "⏺" } else { ic }, rest),
                _ => ("📁", n.name.as_str()),
            };
            tr(&tp, pos2(x + 16.0, r.center().y), Align2::LEFT_CENTER, icon, font * 0.8, k_dim());
            tr(&tp, pos2(x + 40.0, r.center().y), Align2::LEFT_CENTER, name, font * 0.9, k_text());
            let resp = ui.interact(r.intersect(tree_rows), ui.id().with(("nav-pasta", i)), egui::Sense::click());
            if !menu_aberto && segurou(ui, &resp) {
                abrir_menu = Some((Alvo::Pasta(i, name.to_string()), resp.interact_pointer_pos().unwrap_or(r.center())));
            } else if !menu_aberto && (resp.clicked() || resp.double_clicked()) {
                clicks.push(Click::Folder(i, resp.double_clicked()));
            }
        }
        if lib.folders.len() > rows {
            scrollbar(p, tree_rows, first.0, rows, lib.folders.len());
        }

        // ---- músicas da pasta ----
        let head = Rect::from_min_size(list.min, vec2(list.width(), head_h));
        p.rect_filled(head, 0.0, k_panel2());
        let key_w = if s.browser_key { 86.0 } else { 0.0 };
        let bpm_w = if s.browser_bpm { 92.0 } else { 0.0 };
        // Coluna do número da faixa ("01 - ..." da playlist baixada), se a lista tiver.
        let num_w = if lib.tracks.iter().any(|t| t.num.is_some()) { 52.0 } else { 0.0 };
        let x_num = list.left();
        let x_title = list.left() + num_w;
        let x_bpm = list.right() - key_w - bpm_w;
        let x_key = list.right() - key_w;
        // Na fila: setas ▲▼ antes do BPM (tocar sobe/desce uma; segurar e arrastar leva aonde soltar).
        let fila = lib.fila_aberta();
        let x_ctrl = x_bpm - if fila { 112.0 } else { 0.0 };
        // Tocar no título ordena (menor → maior, maior → menor, ordem da pasta); a seta mostra qual.
        use crate::library::Coluna;
        let ordem = lib.ordem;
        let titulo = |ui: &mut egui::Ui, r: Rect, texto: String, col: Coluna, direita: bool, base: Color32| {
            let ativa = ordem.filter(|(c, _)| *c == col);
            let cor = if ativa.is_some() { k_orange() } else { base };
            let tr_r = if direita {
                tr(p, pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, texto, 13.0, cor)
            } else {
                tr(p, pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, texto, 13.0, cor)
            };
            if let Some((_, desc)) = ativa {
                let x = if direita { tr_r.left() - 10.0 } else { tr_r.right() + 10.0 };
                let c = pos2(x, r.center().y);
                let tri = if desc { vec![c + vec2(-5.0, -3.0), c + vec2(5.0, -3.0), c + vec2(0.0, 4.0)] } else { vec![c + vec2(-5.0, 3.0), c + vec2(5.0, 3.0), c + vec2(0.0, -4.0)] };
                p.add(Shape::convex_polygon(tri, k_orange(), Stroke::NONE));
            }
            if ui.interact(r, ui.id().with(("nav-col", col.nome())), egui::Sense::click()).clicked() {
                *COLUNA_CLICADA.lock() = Some(col);
            }
            tr_r
        };
        if num_w > 0.0 {
            titulo(ui, Rect::from_min_max(pos2(x_num, head.top()), pos2(x_title, head.bottom())), "Nº".into(), Coluna::Numero, false, k_dim());
            p.line_segment([pos2(x_title, list.top()), pos2(x_title, list.bottom())], Stroke::new(1.0_f32, k_line()));
        }
        let tt = titulo(ui, Rect::from_min_max(pos2(x_title, head.top()), pos2(x_title + 150.0, head.bottom())), "Música".into(), Coluna::Nome, false, if on_tracks { k_blue() } else { k_dim() });
        tr(p, pos2(tt.right() + 26.0, head.center().y), Align2::LEFT_CENTER, format!("[{:04}]", lib.tracks.len()), 13.0, k_dim());
        if s.browser_bpm {
            titulo(ui, Rect::from_min_max(pos2(x_bpm, head.top()), pos2(x_bpm + bpm_w, head.bottom())), "BPM".into(), Coluna::Bpm, true, k_dim());
            p.line_segment([pos2(x_bpm, list.top()), pos2(x_bpm, list.bottom())], Stroke::new(1.0_f32, k_line()));
        }
        if s.browser_key {
            titulo(ui, Rect::from_min_max(pos2(x_key, head.top()), pos2(list.right(), head.bottom())), "Tom".into(), Coluna::Tom, false, k_dim());
            p.line_segment([pos2(x_key, list.top()), pos2(x_key, list.bottom())], Stroke::new(1.0_f32, k_line()));
        }
        let rows_r = Rect::from_min_max(pos2(list.left(), head.bottom()), list.max);
        let rows = (rows_r.height() / row_h).floor().max(1.0) as usize;
        let n = lib.tracks.len();
        into_view(&mut first.1, &mut ultima.1, lib.track_sel, rows, n);
        let col_setas = fila.then(|| Rect::from_min_max(pos2(x_ctrl, rows_r.top()), pos2(x_bpm, rows_r.bottom())));
        arrastar(ui, rows_r, col_setas, &mut first.1, rows, n, row_h);
        let movendo = MOVENDO.lock().as_ref().map(|m| m.path.clone());
        let lp = p.with_clip_rect(rows_r);
        for (k, i) in (first.1..(first.1 + rows).min(n)).enumerate() {
            let e = &lib.tracks[i];
            let r = Rect::from_min_size(pos2(rows_r.left(), rows_r.top() + k as f32 * row_h), vec2(rows_r.width(), row_h));
            let bg = match (i == lib.track_sel, on_tracks) {
                (true, true) => k_sel(),
                (true, false) => k_sel_off(),
                _ if k % 2 == 0 => Color32::from_rgb(24, 25, 28),
                _ => k_bg(),
            };
            lp.rect_filled(r, 0.0, bg);
            lp.line_segment([pos2(r.left(), r.bottom()), pos2(r.right(), r.bottom())], Stroke::new(1.0_f32, k_panel2()));
            // Nome (▶ verde se está num deck; ✓ se já tocou).
            let is_loaded = loaded.contains(&e.path);
            let played = lib.played.contains(&e.path);
            let col = if is_loaded { k_green() } else if played { k_dim() } else { k_text() };
            let mark = if is_loaded { "▶" } else if played { "✓" } else { "♪" };
            if let Some(nn) = e.num.filter(|_| num_w > 0.0) {
                tr(&lp, pos2(x_num + 10.0, r.center().y), Align2::LEFT_CENTER, format!("{nn:02}"), font * 0.85, k_dim());
            }
            tr(&lp, pos2(x_title + 12.0, r.center().y), Align2::LEFT_CENTER, mark, font * 0.8, if is_loaded { k_green() } else { k_dim() });
            let np = lp.with_clip_rect(Rect::from_min_max(pos2(x_title, r.top()), pos2(x_ctrl - 8.0, r.bottom())));
            let name = if e.artist.is_empty() { e.title.clone() } else { format!("{}  ·  {}", e.title, e.artist) };
            let name = match &e.when {
                Some(w) => format!("{w}   {name}"),
                None => name,
            };
            tr(&np, pos2(x_title + 38.0, r.center().y), Align2::LEFT_CENTER, name, font, col);
            if s.browser_bpm {
                let bpm = e.bpm.filter(|b| *b > 0.0).map_or(String::new(), |b| format!("{b:.1}"));
                tr(&lp, pos2(x_bpm + bpm_w - 10.0, r.center().y), Align2::RIGHT_CENTER, bpm, font, col);
            }
            if let Some(key) = e.key.filter(|_| s.browser_key) {
                let kr = Rect::from_min_max(pos2(x_key + 1.0, r.top()), r.max);
                let good = master_key.is_some_and(|m| keys_match(m, key));
                if good {
                    lp.rect_filled(kr, 0.0, k_green());
                }
                tr(&lp, pos2(x_key + 12.0, r.center().y), Align2::LEFT_CENTER, crate::key::label(key), font, if good { k_bg() } else { col });
            }
            let resp = ui.interact(r.intersect(rows_r), ui.id().with(("nav-musica", i)), egui::Sense::click());
            if !menu_aberto && segurou(ui, &resp) {
                abrir_menu = Some((Alvo::Musica(e.clone()), resp.interact_pointer_pos().unwrap_or(r.center())));
            } else if !menu_aberto && (resp.clicked() || resp.double_clicked()) {
                clicks.push(Click::Track(i, resp.double_clicked()));
            }
            if fila {
                let hz = Rect::from_min_max(pos2(x_ctrl, r.top() + 4.0), pos2(x_bpm - 4.0, r.bottom() - 4.0));
                let arrastando = movendo.as_ref() == Some(&e.path);
                setas(&lp, hz, if arrastando { k_orange() } else { k_text() });
                let h = ui.interact(hz.intersect(rows_r), ui.id().with(("nav-mover", i)), egui::Sense::click_and_drag());
                if !menu_aberto && h.drag_started() {
                    *MOVENDO.lock() = Some(Movendo { path: e.path.clone(), para: i });
                } else if !menu_aberto && h.clicked() && movendo.is_none() {
                    let cima = h.interact_pointer_pos().is_some_and(|q| q.x < hz.center().x);
                    if cima && i > 0 {
                        clicks.push(Click::Mover(e.path.clone(), i - 1));
                    } else if !cima {
                        clicks.push(Click::Mover(e.path.clone(), i + 1));
                    }
                }
            }
        }
        // Arrastando uma música da fila: a linha laranja mostra onde ela entra; na beirada a lista
        // rola; soltou, muda de lugar.
        if let Some(path) = movendo.filter(|_| fila) {
            let (baixo, y, agora) = ui.input(|i| (i.pointer.any_down(), i.pointer.interact_pos().map(|q| q.y), i.time));
            let mut m = MOVENDO.lock();
            if let (Some(mv), Some(y)) = (m.as_mut(), y) {
                let mut rolou = MOVENDO_ROLOU.lock();
                if agora - *rolou > 0.15 {
                    if y < rows_r.top() + row_h * 0.5 && first.1 > 0 {
                        first.1 -= 1;
                        *rolou = agora;
                    } else if y > rows_r.bottom() - row_h * 0.5 && first.1 + rows < n {
                        first.1 += 1;
                        *rolou = agora;
                    }
                }
                let k = ((y - rows_r.top()) / row_h).floor().max(0.0) as usize;
                mv.para = (first.1 + k).min(n.saturating_sub(1));
                let de = lib.tracks.iter().position(|t| t.path == mv.path).unwrap_or(mv.para);
                if mv.para >= first.1 && mv.para < first.1 + rows {
                    let ky = rows_r.top() + (mv.para - first.1) as f32 * row_h;
                    let ly = if mv.para > de { ky + row_h } else { ky };
                    lp.line_segment([pos2(rows_r.left(), ly), pos2(rows_r.right(), ly)], Stroke::new(4.0_f32, k_orange()));
                }
                ui.ctx().request_repaint();
            }
            if !baixo {
                if let Some(mv) = m.take() {
                    clicks.push(Click::Mover(path, mv.para));
                }
            }
        } else if !fila {
            MOVENDO.lock().take();
        }
        if n == 0 {
            let msg = if lib.folders.get(lib.folder_sel).is_some_and(|f| f.has_children) { "Nenhuma música aqui (LOAD abre as subpastas)" } else { "Nenhuma música aqui" };
            tr(&lp, rows_r.center(), Align2::CENTER_CENTER, msg, 16.0, k_dim());
        }
        if n > rows {
            scrollbar(p, rows_r, first.1, rows, n);
        }
        // Pré-escuta é sempre da música selecionada: escolheu outra, a anterior para.
        if crate::preescuta::estado(&self.cmd).is_some_and(|(pp, ..)| lib.tracks.get(lib.track_sel).is_none_or(|t| t.path != pp)) {
            crate::preescuta::parar(&self.cmd);
        }
        // ---- prévia da música selecionada (embaixo da lista) ----
        if previa_h > 0.0 {
            p.rect_filled(previa_r, 0.0, k_panel());
            match lib.tracks.get(lib.track_sel) {
                None => {
                    tr(p, previa_r.center(), Align2::CENTER_CENTER, "Escolha uma música para ver a prévia", 14.0, k_dim());
                }
                Some(e) => {
                    // A análise guardada é lida por trás, só quando a seleção muda.
                    let ja_tem = PREVIA.lock().as_ref().is_some_and(|pv| pv.path == e.path);
                    let mut pedida = PREVIA_PEDIDA.lock();
                    if !ja_tem && pedida.as_ref() != Some(&e.path) {
                        *pedida = Some(e.path.clone());
                        let (path, ctx) = (e.path.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            let saved = crate::store::load(&path);
                            if PREVIA_PEDIDA.lock().as_ref() == Some(&path) {
                                *PREVIA.lock() = Some(Previa { path, saved, cols: Vec::new() });
                                ctx.request_repaint();
                            }
                        });
                    }
                    drop(pedida);
                    // Pré-escuta: ▶ OUVIR toca no fone (a partir de ~1/3); tocar na waveform
                    // ouve a partir dali.
                    // Escolheu outra música: a pré-escuta da anterior para (e esta fica com o OUVIR).
                    let mut est = crate::preescuta::estado(&self.cmd);
                    if est.as_ref().is_some_and(|(pp, ..)| *pp != e.path) {
                        crate::preescuta::parar(&self.cmd);
                        est = None;
                    }
                    if est.is_some() {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    let botao = Rect::from_min_size(previa_r.min + vec2(6.0, 6.0), vec2(92.0, previa_r.height() - 12.0));
                    p.rect_filled(botao, 6.0, if est.is_some() { k_orange() } else { k_blue() });
                    tb(p, botao.center(), Align2::CENTER_CENTER, if est.is_some() { "■ PARAR" } else { "▶ OUVIR" }, 15.0, if est.is_some() { k_bg() } else { k_text() });
                    if !menu_aberto && ui.interact(botao, ui.id().with("nav-ouvir"), egui::Sense::click()).clicked() {
                        if est.is_some() {
                            crate::preescuta::parar(&self.cmd);
                        } else {
                            crate::preescuta::tocar(&self.cmd, &e.path, crate::preescuta::Inicio::Segundos(crate::preescuta::COMECO_S), snap.sample_rate);
                        }
                    }
                    let info = Rect::from_min_max(pos2(botao.right() + 4.0, previa_r.top()), pos2(botao.right() + 4.0 + (previa_r.width() * 0.32).min(300.0), previa_r.bottom()));
                    let ip = p.with_clip_rect(info.shrink(4.0));
                    let arquivo = e.path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    tb(&ip, pos2(info.left() + 10.0, info.top() + 8.0), Align2::LEFT_TOP, &arquivo, 14.0, k_text());
                    let mut pv = PREVIA.lock();
                    let pv = pv.as_mut().filter(|pv| pv.path == e.path);
                    let dur = pv.as_ref().and_then(|pv| pv.saved.as_ref()).map(|sv| sv.low.len() as f64 / crate::track::BINS_PER_SEC);
                    let mut partes = Vec::new();
                    if let Some(b) = e.bpm.filter(|b| *b > 0.0) {
                        partes.push(format!("{b:.1} BPM"));
                    }
                    if let Some(k) = e.key {
                        partes.push(crate::key::label(k));
                    }
                    if let Some(d) = dur {
                        partes.push(format!("{}:{:02}", (d / 60.0) as u32, (d % 60.0) as u32));
                    }
                    partes.push(e.ext.clone());
                    tr(&ip, pos2(info.left() + 10.0, info.top() + 34.0), Align2::LEFT_TOP, partes.join("  ·  "), 13.0, k_dim());
                    let wave = Rect::from_min_max(pos2(info.right() + 6.0, previa_r.top() + 6.0), pos2(previa_r.right() - 8.0, previa_r.bottom() - 6.0));
                    p.rect_filled(wave, 0.0, k_bg());
                    let wresp = ui.interact(wave, ui.id().with("nav-previa-wave"), egui::Sense::click());
                    if !menu_aberto && wresp.clicked() {
                        if let Some(pt) = wresp.interact_pointer_pos() {
                            let frac = ((pt.x - wave.left()) / wave.width()).clamp(0.0, 1.0) as f64;
                            crate::preescuta::tocar(&self.cmd, &e.path, crate::preescuta::Inicio::Fracao(frac), snap.sample_rate);
                        }
                    }
                    match pv {
                        Some(pv) => match &pv.saved {
                            Some(sv) => {
                                let width = wave.width().max(1.0) as usize;
                                if pv.cols.len() != width {
                                    pv.cols = reduzir(&sv.low, &sv.mid, &sv.high, width);
                                }
                                let pal = band_colors();
                                let mut mesh = Mesh::default();
                                let meio = wave.center().y;
                                let alt = wave.height() / 2.0 - 2.0;
                                for (x, c) in pv.cols.iter().enumerate() {
                                    let fx = wave.left() + x as f32;
                                    let hs = layers(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
                                    for (v, col) in hs.into_iter().zip(pal) {
                                        let a = v * alt;
                                        if a > 0.5 {
                                            mesh.add_colored_rect(Rect::from_min_max(pos2(fx, meio - a), pos2(fx + 1.0, meio + a)), col);
                                        }
                                    }
                                }
                                p.add(Shape::mesh(mesh));
                            }
                            None => {
                                tr(p, wave.center(), Align2::CENTER_CENTER, "Ainda não analisada · toque aqui para ouvir daqui", 13.0, k_dim());
                            }
                        },
                        None => {
                            tr(p, wave.center(), Align2::CENTER_CENTER, "lendo…", 13.0, k_dim());
                        }
                    }
                    // Onde a pré-escuta está.
                    if let Some((_, pos, dur)) = est.filter(|(_, _, d)| *d > 0.0) {
                        let x = wave.left() + ((pos / dur).clamp(0.0, 1.0) as f32) * wave.width();
                        p.line_segment([pos2(x, wave.top()), pos2(x, wave.bottom())], Stroke::new(2.0_f32, k_text()));
                    }
                }
            }
        }
        drop(first);
        drop(ultima);
        // Roda do mouse: anda uma linha por "clique" no lado onde o ponteiro está.
        let wheel_on = [(tree_rows, Focus::Folders), (rows_r, Focus::Tracks)].into_iter().filter(|(r, _)| r.width() > 0.0).find(|(r, _)| ui.rect_contains_pointer(*r)).map(|(_, f)| f);
        let mut wheel_steps = 0;
        if wheel_on.is_some() {
            let acc = self.wheel.get() - ui.input(|i| i.raw_scroll_delta.y);
            wheel_steps = (acc / 40.0).trunc() as i32;
            self.wheel.set(acc - wheel_steps as f32 * 40.0);
        }
        drop(a);

        // ---- decks embaixo (clicar carrega a música selecionada) ----
        let shown: Vec<usize> = if four { vec![0, 1, 2, 3] } else { vec![0, 1] };
        let w = (decks.width() - gap * (shown.len() as f32 - 1.0)) / shown.len() as f32;
        for (k, &d) in shown.iter().enumerate() {
            let r = Rect::from_min_size(pos2(decks.left() + k as f32 * (w + gap), decks.top()), vec2(w, decks_h));
            self.draw_mini_deck(p, r, d, tracks[d].clone(), &snap.decks[d]);
            if click(ui, r, ("nav-deck", d)).0 && !menu_aberto {
                clicks.push(Click::Deck(d));
            }
        }

        // ---- o que o mouse fez ----
        let mut a = self.app.lock();
        if FECHAR_CLICADO.swap(false, std::sync::atomic::Ordering::Relaxed) {
            a.big_browser = false;
        }
        if FILTRO_CLICADO.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let f = a.lib.proximo_filtro();
            a.toast(format!("Filtro: {f}"));
        }
        if let Some(c) = COLUNA_CLICADA.lock().take() {
            let m = a.lib.ordenar_por(c);
            a.toast(m);
        }
        if LUPA_CLICADA.swap(false, std::sync::atomic::Ordering::Relaxed) {
            crate::search::open(&mut a);
        }
        if let (Some(f), true) = (wheel_on, wheel_steps != 0) {
            a.lib.focus = f;
            a.lib.scroll(wheel_steps);
        }
        for c in clicks {
            match c {
                Click::Folder(i, _double) => {
                    a.lib.select_folder(i);
                    // Tela de toque: um toque já abre/fecha as subpastas (sem subpastas, vai para
                    // as músicas). No Linux eram dois cliques.
                    a.lib.open_selected();
                }
                Click::Track(i, double) => {
                    a.lib.select_track(i);
                    if double {
                        // Dois cliques numa música: carrega no primeiro deck parado.
                        let t = a.lib.selected_track();
                        let order = [a.side[0], a.side[1], 0, 1, 2, 3];
                        match (t, order.into_iter().filter(|&d| four || d < 2).find(|&d| !snap.decks[d].playing)) {
                            (Some(t), Some(d)) => {
                                crate::preescuta::parar(&self.cmd);
                                self.loader.load_deck(&mut a, d, t.path);
                                a.big_browser = false;
                            }
                            (Some(_), None) => a.toast("Todos os decks tocando: clique no deck de baixo ou use o LOAD"),
                            _ => {}
                        }
                    }
                }
                Click::Mover(path, para) => {
                    a.lib.mover_na_fila(&path, para);
                }
                Click::Deck(d) => match a.lib.selected_track().filter(|_| a.lib.focus != Focus::Folders) {
                    Some(_) if snap.decks[d].playing => a.toast(format!("Deck {} tocando: pare ele ou use o LOAD", d + 1)),
                    Some(t) => {
                        crate::preescuta::parar(&self.cmd);
                        self.loader.load_deck(&mut a, d, t.path);
                        a.big_browser = false;
                    }
                    None => {}
                },
            }
        }

        // ---- músicas apagadas por trás ----
        for (path, r) in std::mem::take(&mut *APAGADAS.lock()) {
            let nome = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match r {
                Ok(()) => {
                    a.lib.esquecer(&path);
                    a.toast(format!("Apagada: {nome}"));
                }
                Err(e) => a.toast(format!("Não deu para apagar {nome}: {e}")),
            }
        }

        // ---- memória interna: cópia andando, cópia que acabou, o que foi tirado ----
        if let Some((f, t)) = *COPIANDO.lock() {
            // Pasta grande: avisa a cada quarto (sem tapar a tela o tempo todo).
            let q = if t > 1 { f * 4 / t } else { 0 };
            let mut aviso = COPIA_AVISO.lock();
            if q > *aviso && q < 4 {
                *aviso = q;
                a.toast(format!("Copiando para a memória interna: {f} de {t}…"));
            }
        }
        if let Some(c) = COPIADA.lock().take() {
            a.lib.relida_interna(&c.copiadas, &[]);
            let n = c.copiadas.len();
            let mut m = match n {
                0 if c.erro.is_none() => "Já está na memória interna".to_string(),
                0 => String::new(),
                1 => format!("Copiada para a memória interna ({})", crate::interna::tamanho(c.bytes)),
                _ => format!("{n} músicas copiadas para a memória interna ({})", crate::interna::tamanho(c.bytes)),
            };
            if c.ja_tinha > 0 && n > 0 {
                m += &format!(" · {} já estavam lá", c.ja_tinha);
            }
            if let Some(e) = &c.erro {
                m = if m.is_empty() { format!("Não copiou: {e}") } else { format!("{m} · parou: {e}") };
            } else if let Some(l) = crate::interna::livre() {
                m += &format!(" · livre: {}", crate::interna::tamanho(l));
            }
            a.toast(m);
        }
        for (path, r) in std::mem::take(&mut *TIRADAS.lock()) {
            let nome = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            match r {
                Ok(()) => {
                    a.lib.relida_interna(&[], std::slice::from_ref(&path));
                    a.toast(format!("Tirada da memória interna: {nome}"));
                }
                Err(e) => a.toast(format!("Não deu para tirar {nome}: {e}")),
            }
        }

        // ---- menu de segurar o dedo (música ou pasta) ----
        if let Some((alvo, em)) = abrir_menu {
            *MENU.lock() = Some(Menu { alvo, em, soltou: false, apagar_armado: None });
        }
        let mut escolha: Option<(u8, Alvo)> = None;
        let na_fila = a.lib.fila_aberta();
        let mut fechar = false;
        if let Some(menu) = MENU.lock().as_mut() {
            let (baixo, agora) = ui.input(|i| (i.pointer.any_down(), i.time));
            if !baixo {
                menu.soltou = true;
            }
            let armado = menu.apagar_armado.is_some_and(|t| agora - t < 4.0);
            let (titulo, itens): (String, Vec<(&str, u8)>) = match &menu.alvo {
                Alvo::Musica(e) => (
                    e.path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    if na_fila {
                        vec![("Ouvir no fone", 8), ("Tirar da fila", 6), ("Ligar o automix", 7), ("Cancelar", 0)]
                    } else {
                        let mut v = vec![("Ouvir no fone", 8), ("Pôr na fila (tag list)", 1), ("Fila + ligar o automix", 2)];
                        // Na memória interna: tirar de lá; fora: copiar para lá (ou apagar do pendrive).
                        if crate::interna::contem(&e.path) {
                            v.push((if armado { "Toque de novo para TIRAR" } else { "Tirar da memória interna" }, 11));
                        } else {
                            if !crate::interna::no_aparelho(&e.path) {
                                v.push(("Copiar para a memória interna", 10));
                            }
                            v.push((if armado { "Toque de novo para APAGAR" } else { "Apagar do pendrive/HD" }, 3));
                        }
                        v.push(("Cancelar", 0));
                        v
                    },
                ),
                Alvo::Pasta(i, nome) if a.lib.folders.get(*i).is_some_and(|n| n.kind == crate::library::NodeKind::Fila) => (
                    plain(nome).to_string(),
                    vec![(if armado { "Toque de novo para LIMPAR a fila" } else { "Limpar a fila" }, 9), ("Ligar o automix", 7), ("Cancelar", 0)],
                ),
                Alvo::Pasta(i, nome) => {
                    let mut v = vec![("Pasta inteira na fila (tag list)", 4), ("Pasta inteira no automix", 5)];
                    if let Some(n) = a.lib.folders.get(*i).filter(|n| matches!(n.kind, crate::library::NodeKind::Dir | crate::library::NodeKind::Source)) {
                        if crate::interna::contem(&n.path) {
                            v.push((if armado { "Toque de novo para TIRAR a pasta" } else { "Tirar a pasta da memória interna" }, 13));
                        } else if !crate::interna::no_aparelho(&n.path) {
                            v.push(("Pasta inteira para a memória interna", 12));
                        }
                    }
                    v.push(("Cancelar", 0));
                    (plain(nome).to_string(), v)
                }
            };
            let item_h = 50.0;
            let w = 400.0;
            let h = 44.0 + itens.len() as f32 * item_h + 8.0;
            let x = (menu.em.x - w / 2.0).clamp(body.left() + 8.0, body.right() - w - 8.0);
            let y = (menu.em.y - 20.0).clamp(body.top() + 8.0, body.bottom() - h - 8.0);
            let caixa = Rect::from_min_size(pos2(x, y), vec2(w, h));
            let fp = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("nav-menu")));
            fp.rect_filled(body.expand(8.0), 0.0, Color32::from_black_alpha(150));
            fp.rect_filled(caixa, 8.0, k_panel());
            fp.rect_stroke(caixa, 8.0, Stroke::new(2.0_f32, k_blue()));
            tb(&fp.with_clip_rect(caixa.shrink(8.0)), pos2(caixa.left() + 14.0, caixa.top() + 22.0), Align2::LEFT_CENTER, &titulo, 15.0, k_text());
            // Fundo: tocar fora fecha (registrado antes dos itens, que ficam por cima dele).
            let fundo = ui.interact(body.expand(8.0), ui.id().with("nav-menu-fundo"), egui::Sense::click());
            for (k, (texto, id)) in itens.iter().enumerate() {
                let r = Rect::from_min_size(pos2(caixa.left() + 8.0, caixa.top() + 44.0 + k as f32 * item_h), vec2(w - 16.0, item_h - 6.0));
                let perigo = matches!(*id, 3 | 9 | 11 | 13);
                fp.rect_filled(r, 5.0, if perigo && armado { k_red() } else { k_panel2() });
                tb(&fp, pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, *texto, 15.0, if perigo && !armado { k_red() } else { k_text() });
                if menu.soltou && ui.interact(r, ui.id().with(("nav-menu", *id)), egui::Sense::click()).clicked() {
                    if perigo && !armado {
                        menu.apagar_armado = Some(agora);
                    } else {
                        escolha = Some((*id, menu.alvo.clone()));
                    }
                }
            }
            if escolha.is_some() || (menu.soltou && fundo.clicked()) {
                fechar = true;
            }
        }
        if fechar {
            *MENU.lock() = None;
        }
        let ligar_automix = |a: &mut crate::app::AppState, cmd: &crate::CmdTx| {
            if a.automix.is_none() {
                let m = crate::automix::alternar(a, cmd);
                a.toast(m);
            }
        };
        match escolha {
            Some((id @ (1 | 2), Alvo::Musica(e))) => {
                let nome = e.title.clone();
                match a.lib.add_to_prepare(e) {
                    Some(_) => a.toast(format!("Na fila: {nome}")),
                    None => a.toast(format!("Já está na fila: {nome}")),
                }
                if id == 2 {
                    ligar_automix(&mut a, &self.cmd);
                }
            }
            Some((6, Alvo::Musica(e))) => {
                if let Some(i) = a.lib.prepare.iter().position(|t| t.path == e.path) {
                    a.lib.prepare.remove(i);
                    let n = a.lib.prepare.len();
                    a.toast(format!("Saiu da fila: {} ({n} na fila)", e.title));
                }
            }
            Some((7, _)) => ligar_automix(&mut a, &self.cmd),
            Some((9, _)) => {
                let n = a.lib.limpar_fila();
                a.toast(format!("Fila limpa ({n} música(s))"));
            }
            Some((8, Alvo::Musica(e))) => {
                if let Some(i) = a.lib.tracks.iter().position(|t| t.path == e.path) {
                    a.lib.select_track(i);
                }
                crate::preescuta::tocar(&self.cmd, &e.path, crate::preescuta::Inicio::Segundos(crate::preescuta::COMECO_S), snap.sample_rate);
            }
            Some((3, Alvo::Musica(e))) => {
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let r = crate::modo::apagar(&e.path);
                    APAGADAS.lock().push((e.path, r));
                    ctx.request_repaint();
                });
            }
            Some((10 | 12, alvo)) => {
                let alvo = match alvo {
                    Alvo::Musica(e) => Some(e.path),
                    Alvo::Pasta(i, _) => a.lib.folders.get(i).map(|n| n.path.clone()),
                };
                let copiando = *COPIANDO.lock();
                if let Some((f, t)) = copiando {
                    a.toast(format!("Já está copiando ({f} de {t}): espere acabar"));
                } else if let Some(p) = alvo {
                    let plano = crate::interna::planejar(&p);
                    let n = plano.len();
                    if n == 0 {
                        a.toast("Nenhuma música nessa pasta");
                    } else {
                        *COPIANDO.lock() = Some((0, n));
                        *COPIA_AVISO.lock() = 0;
                        a.toast(if n == 1 { "Copiando para a memória interna…".to_string() } else { format!("Copiando {n} músicas para a memória interna…") });
                        let ctx = ui.ctx().clone();
                        std::thread::spawn(move || {
                            // Por trás, devagar: o som não pode engasgar por causa da cópia.
                            crate::import::low_priority();
                            let c = crate::interna::copiar(&plano, |f, t| *COPIANDO.lock() = Some((f, t)));
                            *COPIANDO.lock() = None;
                            *COPIADA.lock() = Some(c);
                            ctx.request_repaint();
                        });
                    }
                }
            }
            Some((id @ (11 | 13), alvo)) => {
                let alvo = match alvo {
                    Alvo::Musica(e) if id == 11 => Some(e.path),
                    Alvo::Pasta(i, _) if id == 13 => a.lib.folders.get(i).map(|n| n.path.clone()),
                    _ => None,
                };
                if let Some(p) = alvo {
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let r = crate::interna::tirar(&p).map_err(|e| e.to_string());
                        TIRADAS.lock().push((p, r));
                        ctx.request_repaint();
                    });
                }
            }
            Some((id @ (4 | 5), Alvo::Pasta(i, nome))) => {
                let v = a.lib.musicas_do_item(i);
                let n = a.lib.add_varias(v);
                a.toast(format!("{n} música(s) de {} na fila", plain(&nome)));
                if id == 5 && !a.lib.prepare.is_empty() {
                    ligar_automix(&mut a, &self.cmd);
                }
            }
            _ => {}
        }
    }

    /// Deck em miniatura embaixo do browser: música, tom, tempo restante, BPM e a música inteira
    /// com os hot cues.
    fn draw_mini_deck(&mut self, p: &Painter, r: Rect, d: usize, t: Option<Arc<Track>>, s: &DeckSnap) {
        p.rect_filled(r, 0.0, k_panel());
        let head = Rect::from_min_size(r.min, vec2(r.width(), 22.0));
        p.rect_filled(head, 0.0, k_panel2());
        let num = Rect::from_min_size(head.min, vec2(22.0, 22.0));
        p.rect_filled(num, 0.0, if on_air(s) { deck_tint(d) } else { k_line() });
        tb(p, num.center(), Align2::CENTER_CENTER, d + 1, 14.0, if on_air(s) { k_bg() } else { k_text() });
        let mut right = head.right() - 6.0;
        if let Some(k) = t.as_ref().and_then(|t| crate::key::from_raw(t.key)) {
            right = tb(p, pos2(right, head.center().y), Align2::RIGHT_CENTER, crate::key::label(k), 13.0, k_text()).left() - 8.0;
        }
        let hp = p.with_clip_rect(Rect::from_min_max(pos2(num.right(), head.top()), pos2(right, head.bottom())));
        let title = t.as_ref().map_or("Sem música".to_string(), |t| format!("♪ {}", t.title));
        tr(&hp, pos2(num.right() + 8.0, head.center().y), Align2::LEFT_CENTER, title, 13.0, if t.is_some() { k_text() } else { k_dim() });

        let y = head.bottom() + 4.0;
        tr(p, pos2(r.left() + 8.0, y), Align2::LEFT_TOP, "RESTANTE", 9.0, k_dim());
        let time = if t.is_some() { remain_text(s) } else { "--:--.-".into() };
        tb(p, pos2(r.left() + 8.0, y + 9.0), Align2::LEFT_TOP, time, 24.0, k_text());
        tr(p, pos2(r.right() - 70.0, y), Align2::RIGHT_TOP, "BPM", 9.0, k_dim());
        let bpm = if s.loaded && s.bpm > 0.0 { format!("{:.1}", s.bpm) } else { "--.-".into() };
        tb(p, pos2(r.right() - 8.0, y + 9.0), Align2::RIGHT_TOP, bpm, 24.0, if s.sync_ok && s.loaded { k_green() } else { k_text() });

        // Música inteira, com o que já tocou mais escuro, hot cues e posição.
        let ov = Rect::from_min_max(pos2(r.left() + 8.0, r.bottom() - 26.0), pos2(r.right() - 8.0, r.bottom() - 6.0));
        p.rect_filled(ov, 0.0, k_bg());
        let Some(t) = t else { return };
        let width = ov.width().max(1.0) as usize;
        let pal = band_colors();
        let played = if s.frames > 0.0 { (s.pos / s.frames).clamp(0.0, 1.0) as f32 * width as f32 } else { 0.0 };
        let o = self.overview_for(d, &t, width);
        let mut mesh = Mesh::default();
        for (x, c) in o.cols.iter().enumerate() {
            let fx = ov.left() + x as f32;
            let dim = if (x as f32) < played { 0.35 } else { 1.0 };
            let hs = layers(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
            for (b, v) in hs.into_iter().enumerate() {
                let a = v * ov.height();
                if a > 0.5 {
                    mesh.add_colored_rect(Rect::from_min_max(pos2(fx, ov.bottom() - a), pos2(fx + 1.0, ov.bottom())), pal[b].gamma_multiply(dim));
                }
            }
        }
        p.add(Shape::mesh(mesh));
        let x_of = |pos: f64| ov.left() + (pos / s.frames.max(1.0)) as f32 * ov.width();
        for (i, h) in s.hotcues.iter().enumerate() {
            if let Some(hp) = h {
                let hx = x_of(*hp);
                let lab = Rect::from_center_size(pos2(hx, ov.top() - 4.0), vec2(11.0, 11.0));
                p.rect_filled(lab, 1.0, cue_cor(i));
                tb(p, lab.center(), Align2::CENTER_CENTER, CUE_LETTERS[i], 9.0, k_bg());
            }
        }
        let nx = x_of(s.pos);
        p.line_segment([pos2(nx, ov.top() - 2.0), pos2(nx, ov.bottom() + 2.0)], Stroke::new(2.0_f32, k_text()));
    }
}

/// Nome sem o ícone do começo ("💾 NOVO" → "NOVO").
fn plain(name: &str) -> &str {
    name.trim_start_matches(|c: char| !c.is_alphanumeric())
}

/// Barra de rolagem fina à direita de uma lista.
fn scrollbar(p: &Painter, r: Rect, first: usize, rows: usize, n: usize) {
    let bar = Rect::from_min_max(pos2(r.right() - 4.0, r.top()), r.max);
    let h = (bar.height() * rows as f32 / n as f32).max(20.0);
    let y = bar.top() + (bar.height() - h) * first as f32 / (n - rows) as f32;
    p.rect_filled(Rect::from_min_size(pos2(bar.left(), y), vec2(4.0, h)), 2.0, k_dim());
}
