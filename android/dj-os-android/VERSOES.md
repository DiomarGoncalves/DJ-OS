# Versões do DJ OS Android

Cada versão sai em [Releases](https://github.com/DiomarGoncalves/DJ-OS/releases) com a tag
`android-v<versão>` e o arquivo `dj-os-android-<versão>.apk`. Como instalar e usar:
[GUIA-CENTRAL-MULTIMIDIA.md](../GUIA-CENTRAL-MULTIMIDIA.md).

## 0.1.0 (2026-12-13): primeira versão

O DJ OS como app Android, para transformar uma central multimídia de carro com tela de toque num
aparelho de DJ. Testado numa iMotor TP100 (RK3326, Android 11, 1280×720) com a Pioneer DDJ-REV1.

**Precisa de:** Android 10 ou mais novo, processador ARM (o APK é 32 bits, `armeabi-v7a`), USB
host e de preferência tela 1280×720.

**O que tem**
- 4 decks com waveform colorida, cue estilo CDJ, hot cues, loops, beat jump, sync, keylock,
  scratch, slip, reverse e quantize; efeitos sincronizados à batida.
- Som direto pela USB da DDJ-REV1: master nas saídas 1-2 e fone nas 3-4 (48 kHz, 24 bits). Sem a
  controladora, o som sai pela central.
- Músicas do pendrive ou HD na USB, com BPM, tom e volume analisados. As pastas que o Android cria
  no disco ficam escondidas.
- Browser de toque: ordenar por Nº, música, BPM e tom; coluna Nº para playlist baixada com número;
  dois toques carregam a música; segurar abre o menu (ouvir no fone, fila, automix, apagar; pasta
  inteira na fila ou no automix); pesquisa com teclado próprio.
- **Pré-escuta no fone**: ▶ OUVIR toca a música selecionada só no fone, a partir de 12 s; trocar
  de música para a anterior.
- Automix com a fila como uma pasta no topo do browser: setas ▲▼ (ou segurar e arrastar) mudam a
  ordem, e segurar a pasta limpa a fila.
- Ganho automático (CONFIG → ÁUDIO) para as músicas entrarem no mesmo volume.
- Celular por Bluetooth num deck (centrais iMotor).
- **Modo da central** (CONFIG → SISTEMA): o DJ OS vira a tela inicial e desliga os apps que não
  servem para DJ; o mesmo botão volta ao modo multimídia (centrais iMotor).
- Ferramenta para trocar a logo de quando a central liga (`android/ferramentas/`).

**Instalar:** pelo ADB (`adb install -r dj-os-android-0.1.0.apk`), como no passo 2 do guia.

**Ainda não tem:** mandar o som para caixa Bluetooth (o Android de fábrica da central não deixa) e
controladoras além da REV1 confirmadas no Android (os mapeamentos estão no app, em teste).
