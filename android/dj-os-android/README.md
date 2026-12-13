# DJ OS Android

O DJ OS como app Android, para a central multimídia RK3326 (tela de toque 1280×720) com a
Pioneer DDJ-REV1 na USB. Versão separada do DJ OS do Linux (copiada em 2026-12-11).

- **Som**: direto pela USB da REV1, 4 canais (1-2 master, 3-4 fone), 48 kHz, 24 bits. Sem a REV1,
  sai pela central (sem fone).
- **Controladora**: botões, faders e LEDs da REV1 pela USB, com o mesmo mapeamento do DJ OS.
- **Músicas**: pendrive na USB da central, `Music` e `Download` da memória interna.
- **Tela**: a do DJ OS, com toque (BROWSER na barra de cima; no browser, um toque abre a pasta,
  outro escolhe a música, tocar no deck de baixo carrega).

Passo a passo para usar numa central (instalar, modo DJ, logo, ficha técnica falsa):
[GUIA-CENTRAL-MULTIMIDIA.md](../GUIA-CENTRAL-MULTIMIDIA.md).

Baixar pronto: [Releases](https://github.com/DiomarGoncalves/DJ-OS/releases) (tags `android-v…`); o que mudou em cada versão: [VERSOES.md](VERSOES.md). Gerar o APK: `./construir.sh` (acha o NDK 27 em `~/Android/Sdk` ou em `ANDROID_NDK_HOME`). Como funciona por dentro, regras e o que vem: [CLAUDE.md](CLAUDE.md).

| Pasta/arquivo | O que é |
|---|---|
| `src/` | código (o do DJ OS + `lib.rs`, `usb.rs`, `audio_out.rs`, `pc.rs` do Android) |
| `analise/` | análise das músicas (BPM, grade, tom, volume) |
| `apk/` | projeto Gradle do APK (NativeActivity, sem Java) |
| `mapeamentos/`, `skins/` | mapeamentos de controladora e skins, embutidos no programa |
| `construir.sh` | gera `dj-os-android.apk` |
