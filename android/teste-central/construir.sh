#!/bin/bash
# Gera o APK do teste do DJ OS para a central (Android 11, ARM 32 bits).
#   android/teste-central/construir.sh  ->  android/teste-central/dj-os-teste-central.apk
set -euo pipefail
cd "$(dirname "$0")"
# NDK: ANDROID_NDK_HOME ou o padrão do Android Studio (~/Android/Sdk/ndk/27.2.12479018).
SDK="${ANDROID_HOME:-$HOME/Android/Sdk}"
NDK="${ANDROID_NDK_HOME:-$SDK/ndk/27.2.12479018}"
TC="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
[ -x "$TC/armv7a-linux-androideabi29-clang" ] || { echo "NDK não achado em $NDK (defina ANDROID_NDK_HOME)"; exit 1; }
export ANDROID_HOME="$SDK" ANDROID_NDK_HOME="$NDK"
export CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_LINKER="$TC/armv7a-linux-androideabi29-clang"
export CC_armv7_linux_androideabi="$TC/armv7a-linux-androideabi29-clang"
export CXX_armv7_linux_androideabi="$TC/armv7a-linux-androideabi29-clang++"
export AR_armv7_linux_androideabi="$TC/llvm-ar"
nice -n 10 cargo build --release
J=apk/src/main/jniLibs/armeabi-v7a
mkdir -p "$J"
cp target/armv7-linux-androideabi/release/libdjos_teste_central.so "$J/"
cp "$NDK/toolchains/llvm/prebuilt/linux-x86_64/sysroot/usr/lib/arm-linux-androideabi/libc++_shared.so" "$J/"
(cd apk && ./gradlew --no-daemon -q assembleRelease)
cp apk/build/outputs/apk/release/*-release.apk dj-os-teste-central.apk
echo "pronto: $(pwd)/dj-os-teste-central.apk"
