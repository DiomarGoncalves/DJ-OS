# DJ OS na central multimídia RK3326 (estudo, 2026-12-11)

Ideia do Diomar: usar a central multimídia do Gol (que saiu do carro em 11/12, trocada por um toca-CD
Pioneer) como **aparelho de DJ pequeno**: tela touch de 1280×720, o DJ OS rodando direto num Linux
enxuto (sem Android) e o som saindo pela **DDJ-REV1** pela USB, como já é no aparelho de PC.
Não é um compromisso ainda: é o levantamento do que existe e do que falta.

Regra: **a central tem que poder voltar a ser multimídia** a qualquer momento (seção "Como voltar").

## O aparelho

| Peça | O que é |
|---|---|
| Placa | **TP100-016** "RK26", de 12/04/2025; etiqueta da caixa `B3/S14/64G/CP/AHD/SW65`; modelo `SD_B3` |
| Processador | Rockchip **RK3326** (PX30): 4 núcleos Cortex-A35 (~1,5 GHz), placa de vídeo **Mali-G31** |
| Memória | 4 GB de RAM (o sistema diz; RK3326 com 4 GB é incomum, conferir), 64 GB de eMMC |
| Tela | MIPI DSI, `MIPI_720x1280_MC_JD9365DA_HX` (painel em pé girado para 1280×720), touch |
| USB | 2 cabos USB-A **host** (pendrive, controladora). Não tem USB "device" para o PC: ADB só por Wi-Fi |
| MCU | `IAP90\|CM06.21.03.1M_250217`: chip separado que cuida de energia (ACC, remote), botões, rádio e do chip de som. O Android fala com ele pelo `mcud` (portas `/dev/mcu/*`, que são pts do `mcud`) |
| Som interno | Passa pelo DSP **AK7735** controlado pelo MCU. **Não usamos**: o som do DJ OS sai pela REV1 |
| Sistema de fábrica | Plataforma **iMotor (IMT)**, Android **11** (a tela diz 15), `ro.product.device=auto_rk_t10`, fingerprint `IMT/GKL089` |

Conhecido na comunidade como "Auto RK T10 / TK10 / IAP90 / RK3326" (fórum XDA, links no fim).
O mesmo chip RK3326 está nos portáteis Odroid Go Advance e R36S, que rodam Linux puro.

## Firmware oficial (a base e a volta)

Guardado em `~/firmware-central/` (fora do Downloads, que é limpo de vez em quando):

- `TP100___UI206_______2025.06.01.rar`: o arquivo original baixado do XDA (1,6 GB, CRC conferido).
- `TP100_UI206_2025.06.01/pacote/`: o RAR extraído.
- `TP100_UI206_2025.06.01/analise/`: `boot.img`, `kernel` (Image arm64) e `kernel.config` extraídos.

Versão: **V1.07.05 de 01/06/2025**, `auto_rk_t10`, Android 11, sistema 32 bits (`system_bit=32`),
`CUSTOM_SW_VERSION=32A2_V05`. A central tinha a V1.06.04 de 10/03/2025.

Conteúdo do pacote:

| Arquivo | Para que serve |
|---|---|
| `imtupdate.zip` | OTA Android completo: system, vendor, product, odm, system_ext (`*.new.dat.br`), **boot.img**, **trust.img** e **uboot.img**. Confere `ro.product.device == auto_rk_t10`. **Não grava o recovery.** |
| `imtapps.zip`, `imtext.zip`, `imtui.zip`, `imt_sbin.zip` | Apps, extras, interface (UI206) e binários da iMotor |
| `vehicle_3326s_r.zip` | Parte do veículo (CAN, volante) |
| `config.zip` + `config.bin` | Configuração do aparelho: logos (`logo/*.ppm`), `display_parameters.xml` (tela "XHS 9.0 inch", vcom/avdd), `personize_ro/rw.prop` (fuso, idioma, barra), `imotor_settings.xml`, `radio_config`. Esta é a **config 002** (`RK3326_002_250605`); a central usa a **004** (`RK3326_004_250313`) |
| `MCUAndroid2.bin` + `.CHK` | Firmware do **MCU**. Não gravar sem necessidade (relato no XDA: depois de atualizar o MCU as luzes dos botões apagaram) |
| `auto-recovery`, `erase_userdata`, `mtz_custom` | Arquivos-sinal: entrar na atualização sozinho, **apagar os dados do usuário** antes de gravar, tema |
| `hd_preset_resources/apks/` | Apps de terceiros (Netflix, Spotify, Google, Here, DAB) |

### Como foi a recuperação (11/12)

Ela travou durante um ajuste de som e ficou em ciclo: logo "android" → logo VW (animação de boot) →
reinicia. O MCU seguia vivo (remote ligado). Provável dado corrompido em `/data`.

1. Pendrive em **FAT32** com, na raiz: `auto-recovery`, `erase_userdata`, `mtz_custom`, `imtupdate.zip`,
   `imtapps.zip`, `imtext.zip`, `imtui.zip`, `imt_sbin.zip`, `vehicle_3326s_r.zip`.
   **Sem** MCU, **sem** config (fica a 004 da central) e sem os apps de terceiros.
2. Pendrive num dos cabos USB, apertar o **RST** até aparecer o Android com o triângulo vermelho
   (sem pendrive: "U disk / SD card is not detected"; pendrive vazio: "No upgrade file in u-disk/sdcard").
3. Gravou sozinho ("Android check version success", depois cada .zip) e terminou com
   "update success, remove SD card/USB flash". Senha, se pedir: 888888.

### Ligar o modo desenvolvedor (para o ADB por Wi-Fi)

Na tela de informações da iMotor, tocar no **número da versão** pede uma senha no 7º toque. A senha
é fachada: o código (`BuildNumberPreferenceController2` no `Settings.apk` do system_ext) **liga o
modo desenvolvedor no 5º toque** e só mostra a janela de senha no 7º. Então: tocar 5 a 7 vezes,
fechar a janela de senha sem digitar nada e abrir "Opções do desenvolvedor" pelo **Activity
Launcher** (F-Droid, `de.szalkowski.activitylauncher`; o APK está no backup do pendrive em
`~/Backups/pendrive-NOVO-2026-12-11/`). Lá: Depuração USB + Depuração por Wi-Fi, parear com
`adb pair` e conectar com `adb connect`. O PC precisa estar só no Wi-Fi: com o cabo de rede na
mesma faixa 192.168.1.x a rota até a central se perde.

## O que o kernel de fábrica tem (o que decide a ideia)

Linux **4.19.232**, arm64, compilado com clang do Android. Config embutida (`kernel.config`):

| Precisa | Config | Situação |
|---|---|---|
| REV1 como placa de som | `CONFIG_SND_USB_AUDIO=y` | ✅ |
| Botões da REV1 (MIDI) | `CONFIG_SND_RAWMIDI=y`, **`CONFIG_SND_SEQUENCER` desligado** | ⚠️ o `midir` usa o sequenciador do ALSA no Linux: na central o DJ OS teria que ler o MIDI direto em `/dev/snd/midiC*D*` (raw MIDI). Mudança isolada em `src/midi/` |
| Portas USB host | `CONFIG_USB_XHCI_HCD`, `EHCI`, `DWC2` | ✅ |
| Tela sem Android (KMS para o `cage`) | `CONFIG_DRM_ROCKCHIP=y`, `CONFIG_ROCKCHIP_DW_MIPI_DSI=y` | ✅ |
| Touch | `CONFIG_INPUT_TOUCHSCREEN=y` | ✅ |
| Placa de vídeo (OpenGL do egui) | `CONFIG_MALI_BIFROST=y` (driver da ARM/Rockchip), **sem Panfrost** | ⚠️ precisa da biblioteca Mali G31 da Rockchip para Linux (gbm/wayland, versão casando com o driver do kernel) ou desenhar por software (llvmpipe, mais lento) |
| Bluetooth | `CONFIG_BT=y` | ✅ (falta conferir o chip/firmware do Wi-Fi/BT) |

## Teste do motor de áudio na central (11/12, com o Android de fábrica rodando)

`som_aguenta_o_show` compilado para aarch64 (estático, musl) só com o motor: o crate
`~/DJOS/teste-central-arm` usa os arquivos de `src/engine/` e `src/shared.rs` por `#[path]`, sem
cópia (`cargo test --release --target aarch64-unknown-linux-musl --no-run`), e rodou por ADB em
`/data/local/tmp`. Tempo de processador por bloco de 512 quadros (10,7 ms), 2 decks; igual nas
duas rodadas:

| Situação | Central RK3326 | PC de desenvolvimento |
|---|---|---|
| tocando sem efeito | 0,70 ms | 0,05 ms |
| com EQ, filtro e efeito | 1,79 ms | 0,10 ms |
| 3 efeitos por deck (modo REV1) | 3,23 ms | 0,22 ms |
| keylock com pitch | 6,04 ms (56% do bloco) | 0,50 ms |
| parado 10-80 s depois | 0,74 ms | 0,05 ms |

Conclusão: **2 decks cabem com folga, inclusive keylock**; a central é ~14× mais lenta que o PC e
~3-4× mais lenta que o notebook de 2011 no keylock (o limite de 5 ms do `lento.sh` falha: 6,04).
4 decks com keylock não cabem (~12 ms). A tela roda nos outros 3 núcleos. Falta medir: a tela
(egui na Mali-G31), a REV1 ligada nela e o consumo com o Linux enxuto (sem o Android por baixo).

## DDJ-REV1 ligada na central (11/12)

Num dos cabos USB da central, com o Android de fábrica: acendeu (energia da USB basta) e o
kernel criou a **card 2 `DDJREV1`** ("AlphaTheta Corporation DDJ-REV1 at usb-ff340000.usb-1, high
speed") com `pcmC2D0p` (saída), `pcmC2D0c` (entrada) e **`midiC2D0`** (raw MIDI).
`/proc/asound/card2/stream0`: saída **4 canais** a 48 kHz em S24_3LE ou S16_LE (master + fone),
entrada 2 canais. Ou seja, sem o Android no meio a REV1 abre os 4 canais (o problema dos 2 canais
era do Android). Não deu para tocar som pelo ADB: `/dev/snd/*` é `system:audio` e o shell não está
no grupo `audio`.

## App de teste Android (11/12): `android/teste-central`

Projeto separado (tem `[workspace]` próprio, não entra no build do DJ OS). Usa `src/engine/` e
`src/shared.rs` por `#[path]`, sem cópia. Tela egui (eframe 0.29, glow) numa `NativeActivity`
(sem Java/Kotlin); som pelo AAudio direto (crate `ndk`); waveform dos dois decks rolando e os
mesmos 4 cenários de `som_aguenta_o_show`. Gerar: `android/teste-central/construir.sh` →
`dj-os-teste-central.apk`. Pacote `com.djos.testecentral`.

Achados (a medir de novo em cada mudança):

- **O Android da central é só 32 bits** (`zygote32`, `armeabi-v7a`): o app é obrigatoriamente
  armv7. O motor em 32 bits é mais lento que no teste aarch64 acima. O alvo
  `armv7-linux-androideabi` do Rust vem **sem NEON**; ligando (`target-cpu=cortex-a35`,
  `+neon,+d32` em `.cargo/config.toml`) o keylock caiu de 9,3 para 7,8 ms por bloco de 512 a 48 kHz.
- **O mixer da central roda a 44,1 kHz** (FastMixer, blocos de 512 = 11,6 ms). Abrindo a 48 kHz
  (como o cpal fazia) o som caía no caminho lento com reamostragem: blocos de 1.600-2.800 quadros,
  **220 ms de latência e underruns**. O cpal 0.15 também não pede `LowLatency` no Android. Por isso
  o app abre o AAudio direto: `LowLatency`, `Shared`, taxa nativa, buffer começando em 2 blocos e
  crescendo um bloco por falha. Resultado: faixa *fast* (`F1`), 0 underruns.
- **Tela**: uma linha por pixel na waveform (2.560 `line_segment`) gastava 62% de um núcleo;
  desenhando como uma malha só caiu para 37%. 49-58 FPS em 1280×720 na Mali-G31.

Medido no app (2 decks, saída interna, 44,1 kHz, bloco 512, buffer 1.024 = 23 ms):

| Situação | Carga do motor | Pior bloco | Falhas |
|---|---|---|---|
| tocando sem efeito | 10% | 14% | 0 |
| EQ + filtro + efeito / 3 efeitos | 39% | 53% | 0 |
| keylock com pitch nos 2 decks, mexendo na tela | 60% | 65-68% | 0 |

A latência total que o Android informa até o alto-falante é ~92 ms (mixer + HAL + DSP da central).

- **Sem MIDI no Android da central**: `dumpsys midi` → "Can't find service: midi" e não existe o
  recurso `android.software.midi` (só `android.hardware.usb.host`). Nenhum app lê a REV1 pelo MIDI
  do Android. `/dev/snd/midiC*` é `system:audio` (app não acessa).
- **MIDI pela USB host funciona** (`src/usb_midi.rs`, testado com a REV1 em 11/12): o app acha a
  interface USB-MIDI (classe 1, subclasse 3), pede a permissão, faz `claimInterface(intf, true)` e
  lê os pacotes de 4 bytes por `bulkTransfer` (JNI no `UsbManager`). Chegaram milhares de mensagens
  e **a card `DDJREV1` continuou viva**: o `snd-usb-audio` prende as interfaces de MIDI e de
  streaming com `(void *)-1`, então soltar uma delas não derruba a placa. O manifesto tem filtro
  `USB_DEVICE_ATTACHED` (classe 1/3 e vendor 0x2B73): ao ligar a REV1, o Android oferece abrir o app.
- **O Android da central não toca som em USB**: em `/vendor/etc/audio_policy_configuration.xml` o
  fabricante deixou o `<xi:include href="usb_audio_policy_configuration.xml"/>` **comentado**
  (o `audio.usb.default.so` existe, mas o módulo não carrega: só `primary` e `a2dp`). A REV1 aparece
  como aparelho (`setWiredDeviceConnectionState` tipo 0x4000), mas não vira saída de som. Mudar o
  `/vendor` precisa de root. Saída sem root: **som pela USB direto do app**, como os players com
  "driver USB próprio": pegar a interface 1 da REV1 (saída 4 canais, 48 kHz, S24_3LE ou S16_LE,
  endpoint 1 OUT **síncrono**, um pacote por 1 ms = 48 quadros) e mandar URBs isócronos pelo usbfs
  (`UsbDeviceConnection.getFileDescriptor()` + `USBDEVFS_SUBMITURB`/`REAPURB` no Rust). Síncrono não
  precisa de endpoint de feedback; o próprio ritmo dos URBs vira o relógio do motor. Isso dá os 4
  canais (master + fone), que o Android também não daria.
- **Som pela USB direto funcionou** (`src/usb_audio.rs`, 11/12): `claimInterface` da interface 1,
  `setInterface` no alt 1, `SET_CUR` 48000 no endpoint 0x01, `getFileDescriptor()` e 4 URBs
  isócronos de 4 pacotes (4 ms cada, fila de 16 ms) com `USBDEVFS_SUBMITURB`/`REAPURB` (struct de
  32 bits; o kernel arm64 traduz). Thread com `setpriority(-19)` (permitido para app). Motor em
  48 kHz, 4 canais S24_3LE: master e fone tocaram, play/pause da REV1 funcionou pelo MIDI USB.
  Carga 15% com 2 decks tocando, 0 falhas; a card `DDJREV1` continua viva. Descritores completos e
  a gravação de todos os botões em `~/firmware-central/rev1-midi/` (114 controles; só `B6 18/38` e
  `B6 19/39` não aparecem no `rev1.rs`).

## MCU: primeiros achados (11/12, só no firmware)

Extraídos de `system.img` do OTA (`~/painel_carro/tools/sdat2img.py` + `debugfs`) para
`~/firmware-central/TP100_UI206_2025.06.01/analise/mcu/`:

- `/system/bin/mcud` (18 KB, ARM 32 bits, `user root`, `class core` em `init.imotor.rc`): abre
  uma `ttyS` (a central tem `ttyS0`, `ttyS1`, `ttyS4`, `ttyS5`), configura velocidade com
  `cfsetispeed/cfsetospeed` e cria as pts que viram `/dev/mcu/{key,device,extdevice,setup,strwhl,
  keylearning,can,forward}`. Mensagens: "send frame to mcu failed after retry", "send ack failed",
  **"arm system closed, mcu can power off"**, "arm reboot recovery".
- `/system/bin/mcuforward` (36 KB, usa `libmcu.so`): CAN/OBD/carro, lê a configuração do carro da
  `metazone` e faz **"Now, arm start handshake with mcu!"** / "handshake failed!".
- `/system/bin/mcu_upgrade`: grava o firmware do MCU. Não usar.

Decifrado com Capstone (`~/painel_carro/tools/arm_anotar.py`, que anota chamadas da PLT e textos;
saídas `mcud.anotado.txt`, `mcuforward.anotado.txt` na pasta `mcu/`):

- **Porta**: `mcud` abre **`/dev/ttyS0`** (`O_RDWR|O_NOCTTY|O_NONBLOCK`) a **115200** (`B115200` =
  4098) e cria as pts com `/dev/ptmx` + `symlink` para `/dev/mcu/*`.
- **Quadro** (`android::McuFrame` em `/system/lib/libmcu.so`, que exporta os nomes C++):
  `AA 55 | LEN | TIPO | CMD | PARÂMETROS… | FCS`, com `LEN` = bytes depois dele contando o FCS
  (tamanho total − 3; `FF` se passar de 250) e **`FCS` = −(soma de LEN…último parâmetro) mod 256**
  (a soma de LEN até o FCS dá 0). `McuPool::findFrameHeader` acha o `AA 55`; `hasEnoughData` espera
  `LEN + 3` bytes. `send_mcu_command(tipo, cmd, params, n)` monta e manda.
- **Handshake do `mcuforward`** (canal CAN/forward, `mcu_client_init(0x88)`): manda
  `tipo 01, cmd 82, [04 00]` a cada 30 ms até o MCU responder `tipo 01, cmd 29`; aí manda
  `tipo 01, cmd 82, [05 00]`. Quadro: `AA 55 05 01 82 04 00 74`. Falta saber se a energia/luz da
  tela depende disso ou de outro canal (o `mcud` também avisa "arm system closed, mcu can power
  off" ao desligar).
- Ler a serial ao vivo precisa de root (`/dev/ttyS0` e `/dev/mcu/*` são do root); o shell do ADB
  não lê. Isso pesa a favor de começar pela versão Android (seção "Caminhos").

## Caminhos

**A. Linux enxuto com o kernel de fábrica (o preferido).** Manter o `boot.img` (kernel + device
tree que já sabem a tela, o touch e a USB) e trocar o Android por uma raiz Ubuntu/Debian **arm64**
mínima feita com o mesmo `mmdebstrap` da ISO, com `cage` + PipeWire + DJ OS compilado para aarch64.
Liga em segundos e só roda o DJ OS.

**B. Android capado.** O DJ OS como app Android, em cima do firmware de fábrica. Mais rápido de
fazer, mas foi deixado de lado em 2026-10-31 (no Android a REV1 pode abrir só 2 canais, sem CUE, e
tem o atraso do som). Testado em 11/12 (seção "App de teste Android"): motor e tela cabem, inclusive
keylock nos 2 decks. Este firmware não tem MIDI nem som em USB: o app lê o MIDI da REV1 pela USB
host (feito e testado) e vai precisar mandar o som para ela por conta própria (isócrono pelo usbfs).

## Pendências (em ordem)

1. **MCU**: o que o `mcud` (e o `McuManagerService` do system_server) mandam para o MCU para a placa
   ficar ligada, a luz da tela acesa e o MCU não reiniciar a placa. Sem o Android isso some, então o
   Linux enxuto precisa de um "mcud mínimo". Estudar o `mcud` e o `mcu.services.jar` do firmware
   (vendor/system) e as portas `/dev/ttyS*`.
2. **Device tree**: tirar o dtb do `boot.img` e anotar os nós da tela, touch, USB, MCU (UART) e
   luz da tela.
3. **Placa de vídeo**: achar a biblioteca Mali G31 para Linux que casa com o driver deste kernel; se
   não der, medir o egui com llvmpipe a 1280×720.
4. **MIDI**: entrada por raw MIDI quando não houver sequenciador.
5. **Desempenho**: o A35 é bem mais fraco que o notebook de 2011. Rodar `som_aguenta_o_show` e
   `sessao_longa_de_mixagem` na central antes de prometer 4 decks; o keylock é o mais pesado
   (1,48 ms por bloco de 10,7 ms no notebook velho).
6. **Gravar sem estragar a volta**: o Linux enxuto vai nas partições de sistema/boot. **Nunca
   gravar `recovery`, `uboot`, `trust` nem o MCU** com coisa nossa: é o recovery (RST + pendrive) que
   garante a volta.

## Gravar um sistema nosso: o que trava (12/12)

- **O pacote de atualização é assinado pela iMotor**: o `imtupdate.zip` tem `otacert` próprio
  (`emailAddress = imotor@imotorinfo.com`, SHA1 `A7:0A:E0:46:…:F2:AE`, `release-keys`), não a chave de
  teste do AOSP. Se o recovery confere a assinatura, ele recusa um zip nosso. Falta testar (sem
  risco) com um zip que só escreve uma mensagem: se recusar, a central volta a ligar normal.
- A central não tem USB "device" à vista (os dois cabos são host), então o `rkdeveloptool`/modo
  maskrom pelo PC não está disponível sem abrir e achar o OTG na placa.
- Sem root não dá para ouvir o MCU na `ttyS0` (pendência 1), e sem o "mcud mínimo" o Linux enxuto
  pode ficar com a tela apagada ou ser desligado pelo MCU.

### Achados de 12/12 (pelo ADB, sem mexer em nada)

- **SELinux permissivo** (`getenforce` = Permissive, `ro.boot.selinux=permissive`) e **bootloader
  destravado** (`ro.boot.verifiedbootstate=orange`): um `boot.img` modificado (Magisk) deve ligar.
  `veritymode=enforcing` no system: não dá para mexer em arquivos do `/system`.
- Os zips extras do pendrive (`imtapps`, `imtext`, `imtui`, `vehicle`) não são assinados, mas os
  arquivos deles já vêm dentro do system (datas de 2017-08-04 na central). Não servem de porta.
- O recovery da iMotor está em `imt_sbin.zip` (`system/bin/recovery`, ARM 32): confere a assinatura
  do OTA ("failed to verify whole-file signature", `/system/etc/security/otacerts.zip`).
- **A USB tem OTG**: `/sys/bus/platform/devices/ff2c0000.syscon:usb2-phy@100/otg_mode` (hoje `host`;
  o CarPlay troca para `peripheral`, ver `/system/bin/ltlink.sh`). Com um cabo USB A-A (macho-macho)
  no conector OTG, o modo bootloader (`adb reboot bootloader`: fastboot ou rockusb) deve aparecer no
  PC. É o caminho para gravar um `boot.img` com Magisk (root) e, depois, o sistema próprio.
- Serviço root de modelo: `/system/etc/init/ltlink.rc` (`user root`, `seclabel u:r:shell:s0`).

## Celular no deck pelo Bluetooth da central (12/12)

Funciona (testado com iPhone, deck 3, efeito por cima). O que a central tem de esquisito:

- Pilha Bluetooth "goc" (`gocsdk`, root): só recebe som (A2DP sink). Sem alguém do aparelho dar
  play e segurar o foco do som, ela pausa o celular. O DJ OS dá play pelo
  `BluetoothMediaBrowserService` (o mesmo que o app de música da iMotor faz).
- O som sai como faixa normal do AudioFlinger (44,1 kHz, `USAGE_MEDIA`), mas com
  `AUDIO_FLAG_NO_MEDIA_PROJECTION` (uid 0 não tem pacote): captura de app (MediaProjection) não pega.
- O módulo de captura interna existe (`/vendor/lib/hw/audio.r_submix.default.so`), mas a linha
  dele em `/vendor/etc/audio_policy_configuration*.xml` está comentada. Sem ele, nenhum app captura
  som ("Unable to find audio module for submix"). Original guardado em
  `~/firmware-central/audio-original/`.
- Solução: ajudante root (`CapturaRoot` por `app_process`, chamado pelo `messi`) liga o r_submix
  por bind mount (só na memória) e registra a regra "uid 0 → captura". Detalhes em
  `android/dj-os-android/CLAUDE.md` e `src/phone.rs`.

## Como voltar a ser multimídia

Igual à recuperação de 11/12: pendrive FAT32 com os arquivos do pacote oficial na raiz, RST, esperar
"update success". O OTA oficial regrava system, vendor e boot e apaga os dados; o recovery continua o
de fábrica. Depois, se quiser o Painel do carro de volta, ele está em `~/painel_carro`.

## Fontes

- XDA: [Auto RK T10 new Firmware from 2025 *tested](https://xdaforums.com/t/auto-rk-t10-new-firmware-from-2025-tested.4735971/)
- XDA: [Hodozzy / IMT Rockchip HU firmware dump + Magisk root notes (auto_rk_t10, Android 11 "15")](https://xdaforums.com/t/hodozzy-imt-rockchip-hu-firmware-dump-magisk-root-notes-auto_rk_t30-auto_rk_t10-android-11-dressed-as-15.4797712/)
- XDA: [AUTO RK T10/TK10/IAP90/RK3326: boot logo, animação e linhas da ré](https://xdaforums.com/t/auto-rk-t10-tk10-iap90-rk3326-how-i-changed-boot-logo-boot-animation-top-bar-logo-and-reverse-guidelines.4791315/)
- Dados do aparelho levantados por ADB quando ele funcionava (novembro de 2026), registrados no
  projeto `~/painel_carro`.

## Modo DJ da central e logo de boot (12/12)

- **Modo DJ** (CONFIG → SISTEMA → Modo da central, `android/dj-os-android/src/modo.rs`): desativa
  com `pm disable-user` a lista `DESATIVAR` (apps da iMotor de carro, GPS, Chrome, Google; Gboard,
  Bluetooth, ventilador e volante ficam) e põe o DJ OS como tela inicial (`set-home-activity`; o
  manifest tem o filtro HOME). O modo MULTIMÍDIA reativa a mesma lista e devolve o
  `com.android.launcher3`. Roda como root pelo `messi`; estado em `/data/local/tmp/djos-modo/estado`.
  Pelo PC: `adb shell sh /data/local/tmp/modo-dj.sh` (o `pm` funciona também como shell).
- **Logo de boot**: o u-boot e o `bootanimation` da iMotor leem a partição `/bootlogo` (ext4,
  mmcblk0p20). `config/logo_data/logo_1280x720.ppm` (Android: cabeçalho "P3" mas pixels binários
  BGR, posição da tela) e `uboot_logo_1280x720_90.ppm` (RGB, 720×1280, girada 90° horário). O
  `bootanimation` procura `/bootlogo/config/bootanimation.zip` antes da animação padrão do Android
  (zip sem compressão, `desc.txt` + `part0`). Os do DJ OS estão em `~/firmware-central/logo-djos`;
  os originais (VW) em `~/firmware-central/logo-original` e na central em
  `/data/local/tmp/djos-logo/backup`. O app de logo da iMotor regrava `logo_data` se for usado.
