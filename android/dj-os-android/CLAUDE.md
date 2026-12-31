# DJ OS Android — regras e como o sistema funciona

Esta pasta é a **versão Android do DJ OS**, separada do DJ OS do Linux (a raiz do repositório).
Foi copiada dele em 2026-12-11 e segue o próprio caminho: **correção feita aqui não precisa ir
para o Linux, e vice-versa** (decisão do Diomar: "são duas versões distintas, o mesmo conceito com
ideias diferentes"). Não importe nada de `../../src`; tudo que esta versão usa está nesta pasta.

Escreva em português do Brasil (código, comentários, textos da tela e commits), como no resto do
projeto.

## Para que serve

DJ OS rodando na **central multimídia de carro RK3326** (Android 11 de fábrica, tela de toque
1280×720) com a **Pioneer DDJ-REV1** ligada na USB: som em 4 canais (master + fone) e
botões/LEDs da REV1, tudo pela USB. Depois desta versão, a ideia é um firmware próprio (Linux
enxuto) na mesma central.

Estudo completo da central (hardware, firmware, recuperação, MCU, medições):
`../../docs/desenvolvimento/central-rk3326.md`. Visão geral desta versão: [README.md](README.md).

## A central (o que decide o código)

- **Android só 32 bits** (`armeabi-v7a`, `zygote32`): o APK é armv7. O alvo do Rust vem sem NEON;
  `.cargo/config.toml` liga `cortex-a35` + `+neon,+d32` (keylock 9,3 → 7,8 ms por bloco).
- **Sem serviço MIDI** no Android e **HAL de áudio USB desligado** no firmware: o Android não lê a
  REV1 nem toca nela. Por isso `src/usb.rs` abre a REV1 sozinho (JNI só para abrir; o resto é
  usbfs no Rust). Não tente usar `android.media.midi`, cpal/oboe para a REV1 nem o AudioManager.
- O mixer da central roda a **44,1 kHz**; a REV1 só tem **48 kHz**. O motor roda a 48 kHz (`FS`
  em `audio_out.rs`); sem a REV1 o AAudio reamostra (mais atraso, só para quando ela não está).
- Processador fraco (4× Cortex-A35): **otimizar sempre**. Medir na central, não no PC.
- **Fone baixo = energia da USB, não software** (investigado em 2026-12-16). A REV1 não tem
  volume na USB (sem Feature Unit) e os botões MASTER/FONE são só MIDI: o volume é todo do motor.
  Medido: o fone sai a -0,6 dB (o teto) na central e no Linux, mesmo formato (alt 1, S24_3LE, 48 kHz),
  e no notebook soa bem mais alto. A USB da central é fraca: com um **HD de disco** na outra porta
  (ou cabo ruim) o amplificador de fone da REV1 perde força (a REV1 pisca ao ligar o HD; a central
  chegou a reiniciar ao tirar o HD); o master quase não sente. Solução: pendrive no lugar do HD, ou
  HD/REV1 com 5 V próprios (step down dos 12 V, cabo USB com o vermelho cortado do lado da central e
  terra comum). Porta OTG (`dwc2`, USB 1) dá picotes no som: a REV1 fica na EHCI (USB 2). Medidor
  em CONFIG → ÁUDIO (botão do fone que chegou, picos do fone e do master); fone com reforço
  (`fone_gain`, ×4, ligado de fábrica). Não suba mais o ganho: passar de 0 dB só distorce.

## Como funciona (o que mudou em relação ao Linux)

| Parte | Linux | Aqui |
|---|---|---|
| Entrada | `main.rs` | `lib.rs` (`rodar`, `android_main`) e `pc.rs` (janela de teste no PC) |
| Som | `pw_out.rs` (PipeWire) + `audio_out.rs` (cpal) | `audio_out.rs`: motor único em `MOTOR`; REV1 pela USB (`usb.rs`, URBs isócronos, 4 canais S24_3LE) ou saída da central (AAudio). Ligar/desligar a REV1 troca a saída sem perder os decks |
| MIDI | `midir` | `usb.rs` lê bulk e chama `midi::entrada`; LEDs por `midi::SAIDA`; `midi::PORTA` = nome da controladora |
| Bluetooth, celular, firmware | BlueZ, PipeWire, `.djos` | `bluetooth.rs`, `phone.rs`, `firmware.rs` só com os nomes que o resto usa (não fazem nada) |
| `pw_out.rs` | saída PipeWire | só constantes (`NO_OUTPUT`, `BUFFER`, `PREFERIDA`) e temperatura/MHz |
| Dados (`~/DJOS`) | casa do usuário | `HOME` = pasta do app: `/sdcard/Android/data/com.djos.android/files/DJOS` (no PC: `~/.local/share/dj-os-android-pc/DJOS`, separado do DJ OS do Linux) |
| Músicas | `/media/<usuário>`, `~/Música` | `/storage/<id>` (pendrive/HD) e "Músicas internas" (Music/Download do Android ficam de fora) |
| Toque | mouse/teclado | botão BROWSER na barra de cima, FECHAR no browser, um toque abre pasta, tocar no deck de baixo carrega; sem rodapé de atalhos |

| Tela | egui_glow do crates.io | `vendor/egui_glow` com `highp` nos shaders (`[patch.crates-io]`): com `mediump` a Mali-G31 desenhava as letras riscadas. Não tirar o patch ao atualizar o egui |
| Tamanho da letra | zoom da tela 100-130% | Sem zoom (tela sempre 100%, sem pulo ao trocar de tela). `SCALES` (até 160%) vira `ui::LETRA`: só as letras crescem, e só até 20 px (letra grande já se lê e não cabe maior nos quadros). Medidas que dependem da letra usam `ui::letra(tam)`. Barra de cima em fila; texto que não cabe some ou vira "REV1" |
| Toque no browser | roda do mouse | arrastar o dedo rola a lista (`arrastar` em `navegador.rs`) sem mudar a seleção; a lista só pula até a seleção quando ela muda (BROWSE da REV1) |
| Celular no deck (CONFIG → CELULAR) | PipeWire (o DJ OS vira caixa Bluetooth) | Celular pareado no Bluetooth da **central**. O `gocsdk` (uid 0) toca com `AUDIO_FLAG_NO_MEDIA_PROJECTION`, então MediaProjection não pega: `src/phone.rs` escreve `files/celular.sh` e chama o serviço root `messi` (`setprop sys.messi.*` + `ctl.start messi`, dá porque o SELinux é Permissive). O script liga o `r_submix` (bind mount da config de áudio, só na memória) e roda `CapturaRoot` por `app_process`: regra "uid 0 → captura" (`ROUTE_FLAG_LOOP_BACK`, o som some dos alto-falantes da central) e PCM 16 bits 48 kHz pelo socket abstrato `djos_celular`. Desconectou, o ajudante sai. A activity dá play no Bluetooth (sem foco o goc pausa o celular). Registro do ajudante: `/data/local/tmp/djos-celular.log` |
| Modo da central (CONFIG → SISTEMA) | — | `src/modo.rs`: modo DJ = DJ OS como tela inicial (filtro HOME no manifest) + `pm disable-user` da lista `DESATIVAR`; modo MULTIMÍDIA desfaz. Root pelo `messi` (para o ajudante do celular antes). Logo de boot e detalhes em `docs/desenvolvimento/central-rk3326.md` |
| Browser de toque (só Android) | — | `src/ui/principal/navegador.rs`: título Nº/Música/BPM/Tom ordena (`Library::ordenar_por`, ↑ ↓ ordem da pasta); coluna Nº = número do arquivo ("01 - ...", playlist do Spotify; `numero_da_faixa`), pasta já vem nessa ordem; segurar o dedo 0,6 s (`segurou`) abre o menu: fila (tag list), fila + automix, apagar (2 toques, `modo::apagar`: normal e, sem permissão, root pelo `autorun`), pasta inteira na fila/automix (`musicas_do_item`, com subpastas); memória interna (`src/interna.rs`): música/pasta de fora do aparelho → "Copiar para a memória interna" (thread de baixa prioridade, mantém a data de modificação = mesma chave da análise, pula o que já tem com o mesmo tamanho, confere espaço com 300 MB de folga), música/pasta de dentro dela → "Tirar da memória interna" (2 toques, no lugar do apagar); depois `Library::relida_interna` refaz só o galho da memória interna e a pesquisa; faixa de prévia embaixo da lista (análise guardada lida por trás, waveform da música inteira; CONFIG → BROWSER desliga); BROWSER/CONFIG da barra de cima funcionam como abas; lupa abre a pesquisa. Fila sem coluna própria: item "▶ Automix · fila" no topo da árvore (`NodeKind::Fila`, `atualizar_fila`, aparece com automix ligado ou fila com música; o nó "Combina com" saiu da árvore); na fila aberta, setas ▲▼ (`setas`, `MOVENDO`: toque = ±1, arrastar a partir delas = solta onde a linha laranja mostra; a lista não rola quando o dedo começa nelas) → `Library::mover_na_fila`; segurar o nó da fila: limpar (2 toques). Pré-escuta no fone (`src/preescuta.rs`: `track::Leitor` lê aos poucos, `Cmd::PreviewAttach` toca só no fone, por cima do knob CUE/MASTER; para ao fechar o browser, carregar no deck ou escolher outra música; ▶ OUVIR começa em `preescuta::COMECO_S` = 12 s) |
| Máquinas de efeito (só Android) | — | RMX 1000 e IGNITE: controles e pesquisa em [EFEITOS-RMX.md](EFEITOS-RMX.md). Som em `src/engine/rmx/` (depois da soma dos decks, antes do volume do master), telas em `src/ui/rmx.rs`. A tela é a dona do estado (`Tela`) e manda `Params` inteiro (`Cmd::Rmx`) quando muda. Conjunto na barra de cima: EXT liga/desliga, chama = IGNITE, raio = RMX 1000, **uma máquina por vez** (escolher uma desliga a outra). Toque próprio com vários dedos (`Dedos`, lê `Event::Touch`): o egui só entende um. Fora de uso a máquina **dorme** (`Params::usa`, `Rmx::dorme`): tocar sem ela não pode custar nada a mais. CONFIG → CONTROLADORA → misturar efeitos (`rmx_misturar`). Efeito novo não entra se o som for passar de 85% do processador (`CARGA_MAX`, pesos medidos na central em `PESO_*`); passando de 93% por 1 s, os ligados saem sozinhos (`alivia`) |

**Testar o tamanho na central, não no PC**: a tela é 1280×720 em 9" (~0,16 mm por pixel; letra de 12 px
fica com menos de 1 mm). Foto: `adb exec-out screencap -p > tela.png`.

O resto (`engine/`, `midi/rev1.rs`, `library.rs`, `ui.rs`, `settings.rs`, automix, gravação) é o
código do Linux como estava em 2026-12-11.

## Gerar, instalar, testar

  Corte do fone nas batidas fortes com volume alto (16/12): o amplificador de fone da REV1 puxa mais
  corrente e a USB da central não aguenta. Solução: CONFIG → ÁUDIO → "Limite do fone" (slider
  50–100%, `fone_limite` no config.txt, `Cmd::FoneLimite`: o botão no máximo vira esse ponto; padrão
  50% no Android, testado sem cortes). SSD no lugar do HD gasta bem menos energia (teste de 16/12 com
  o SSD do Ventoy, pasta MUSICAS).
- APK: `./construir.sh` → `dj-os-android.apk` (precisa do NDK 27.2 em `~/Android/Sdk/ndk/27.2.12479018`
  e do alvo `armv7-linux-androideabi`).
- Instalar na central por ADB Wi-Fi: `adb -s <ip>:<porta> install -r -g dj-os-android.apk`; abrir:
  `adb shell am start -n com.djos.android/android.app.NativeActivity`. Registro:
  `adb logcat | grep " djos"` (os `eprintln!` também vão para lá, com o resumo de 1 em 1 minuto).
- Tela no PC (sem som, 1280×720): `cargo run --release --bin dj-os-android-pc`.
- Foto da tela no PC (sem precisar da central): `DJOS_FOTO=/caminho/tela.ppm [DJOS_TELA=config|browser|rmx|ignite]
  ./target/release/dj-os-android-pc` salva a tela depois de ~2 s e fecha. Na central:
  `adb exec-out screencap -p > tela.png`.
- Testes do motor no PC: `cargo test --release` (ver a regra abaixo).
- Ao ligar a REV1, o Android pergunta se abre o DJ OS e dá a permissão de USB (filtro em
  `apk/src/main/res/xml/controladora_usb.xml`).

## Mudou o som, testa o som (regra do Diomar, 2026-11-15)

Os pocos do show de 13/11 vieram de uma atualização do motor que deixou o deck parado 30× mais
lento (números denormais). Por isso **toda mudança no motor de áudio** (`src/engine/`,
`src/audio_out.rs`, `src/usb.rs` na parte do som, efeitos, keylock, `analise/src/track.rs`) só vai
para o APK depois de:

1. `cargo test --release` passar inteiro, incluindo `som_aguenta_o_show`, `sem_rajadas_no_bloco`,
   `sem_estalos_nos_efeitos_e_comandos` e `master_no_maximo_nao_distorce` (rode
   `som_aguenta_o_show` sozinho se o PC estiver ocupado).
2. **Medir na central**: o motor em 32 bits na central, com os 2 decks, foi (2026-12-11, bloco de
   512 a 48 kHz) tocando 0,96 ms; EQ+filtro+efeito 2,23; 3 efeitos 3,98; keylock com pitch 7,81 ms
   (de 10,7). No app com a REV1: 15% de carga tocando, 0 falhas. Comparar com isso e anotar no commit.
3. Mudança que altera o som em si: WAVs de antes e depois para ele ouvir.

## O que vem (pedido do Diomar, 2026-12-11)

- Estética preta igual à tela principal; inspiração nas telas da XDJ-AZ **sem copiar a tela dela**:
  - barra de cima em todas as telas (BROWSER, PLAYLIST, PESQUISA, engrenagem de CONFIG);
  - **configuração refeita em painéis**: grupos emoldurados com título e opções lado a lado
    (a escolhida acesa em azul), um toque escolhe; na aba MIXER, desenho do mixer **da REV1** no
    meio com linhas até cada grupo. Manter todas as opções que já existem em `settings.rs`;
  - **teclado na tela** para a pesquisa (desenhado no DJ OS, não o do Android).
- Manter o **modo de 3 efeitos por lado da REV1** (`fx_rev1`). CONFIG → CONTROLADORA →
  "Efeitos nos botões FX 1/2/3": 1 POR LADO / 3, UM POR VEZ / 3, JUNTOS (`fx_juntos`: FX 1/2/3
  acendem e apagam cada um, a alavanca liga os acesos; não entra mais um acima de 85% de carga e
  acima de 93% por 1 s fica só o último, `App::mediu_carga`). Central, 29/12, por bloco de 10,7 ms:
  3 efeitos por deck 4,08 ms; keylock com pitch 7,97; com ECHO + FLANGER nos dois decks 9,80; com os
  3 efeitos 10,67 (não cabe: é a proteção que segura).
- LEDs da REV1 funcionando (já vão por `midi::SAIDA`; conferir na controladora).
- Botões físicos da central (power, casinha, voltar, volume + e −) para funções do DJ OS
  (ex.: abrir o browser). Testar quais chegam no app (o power e a casinha o sistema pode segurar).
- `B6 18/38` e `B6 19/39` da REV1 chegam e não estão no `rev1.rs` (dois knobs do canal geral).
- Desempenho: a tela gasta ~35-45% de um núcleo parada; medir e baixar (a waveform em malha única,
  como no app de teste `../teste-central`, caiu de 62% para 37%).
