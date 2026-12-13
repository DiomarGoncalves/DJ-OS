#!/system/bin/sh
# Instala a logo de boot gerada pelo logo_boot.py numa central iMotor. Roda como root pelo
# serviço autorun (ver GUIA-CENTRAL-MULTIMIDIA.md). Antes guarda a logo que estava.
exec > /data/local/tmp/root.out 2>&1
L=/data/local/tmp/djos-logo; C=/bootlogo/config
mkdir -p $L/backup
[ -n "$(ls $L/backup 2>/dev/null)" ] || cp -p $C/logo_data/* $L/backup/
for f in $L/*.ppm; do
  n=$(basename $f); cp $f $C/logo_data/$n; chown system:system $C/logo_data/$n; chmod 666 $C/logo_data/$n
done
if [ -f $L/bootanimation.zip ]; then
  cp $L/bootanimation.zip $C/bootanimation.zip; chown system:system $C/bootanimation.zip; chmod 644 $C/bootanimation.zip
fi
sync
ls -la $C/logo_data $C/bootanimation.zip
echo FIM
chmod 644 /data/local/tmp/root.out
