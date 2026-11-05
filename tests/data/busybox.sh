# busybox uyumluluk betiği: ayni betik ana makinede ve OS icinde `busybox ash` ile calisir, ciktilar karsilastirilir.
# Zaman, i-node, PID gibi degisken seyler basilmaz. Her bolum `== ad` ile baslar.
set -e
cd "$1"
busybox mkdir -p d
cd d
printf 'banana\napple\ncherry\napple\n' > f1
printf '3 x\n1 y\n2 z\n' > f2
printf 'hello world\nfoo bar\n' > f3
echo "== sort uniq"
busybox sort f1
busybox sort -r f1
busybox sort f1 | busybox uniq -c
busybox sort -u f1
echo "== sed"
busybox sed 's/a/A/g' f1
busybox sed -n '2p' f1
busybox sed '/apple/d' f1
busybox sed -e 's/an/AN/' -e 's/$/!/' f1
echo "== awk"
busybox awk '{s+=$1} END{print s}' f2
busybox awk '{print $2, NR}' f2
busybox awk 'BEGIN{for(i=1;i<=3;i++) printf "%d ", i*i; print ""}'
echo "== grep"
busybox grep -c apple f1
busybox grep -v apple f1
busybox grep -n an f1
busybox grep -E 'a.p|ch' f1
echo "== cut tr rev tac"
busybox cut -d' ' -f2 f2
busybox tr a-z A-Z < f3
busybox rev f3
busybox tac f1
echo "== wc head tail"
busybox wc f1 f3
busybox head -n 2 f1
busybox tail -n 1 f1
busybox wc -c < f3
echo "== find xargs"
busybox mkdir -p t/a t/b
busybox touch t/a/x.c t/b/y.c t/b/z.h
busybox find t -name '*.c' | busybox sort
busybox find t -type d | busybox sort
echo a b c | busybox xargs -n1 echo item
echo "== tar"
busybox tar cf out.tar t
busybox tar tf out.tar | busybox sort
busybox mkdir x
(cd x && busybox tar xf ../out.tar && busybox find t | busybox sort)
echo "== diff cmp"
busybox diff f1 f3 || echo "diff st=$?"
busybox cmp f1 f1 && echo "cmp igual"
busybox cmp f1 f3 || echo "cmp fark"
echo "== expr seq printf"
busybox expr 6 '*' 7
busybox seq 1 5 | busybox tr '\n' ' '
echo
busybox printf '%s=%d|%5.2f|%x\n' a 5 3.14159 255
echo "== md5 sha256"
busybox md5sum f1
busybox sha256sum f1
echo "== gzip"
busybox gzip -c f1 > f1.gz
busybox gunzip -c f1.gz
busybox gzip -c f1 | busybox gunzip | busybox wc -l
echo "== ash dili"
i=0
while [ $i -lt 3 ]; do echo i$i; i=$((i+1)); done
for f in f*; do echo $f; done
echo $(echo sub) $((2+3*4)) ${i}x
case abc in a*) echo case-ok;; *) echo case-yok;; esac
x=${undefined:-varsayilan}; echo $x
f() { echo "fonksiyon $1"; }
f ekim
if [ -f f1 ] && [ ! -f yok ]; then echo test-ok; fi
echo "== cp mv rm"
busybox cp f1 g1
busybox mv g1 g2
busybox cat g2 | busybox wc -l
busybox rm g2
[ -f g2 ] || echo silindi
echo "== od hexdump dd truncate"
busybox od -c f3 | busybox head -n 2
busybox hexdump -C f3 | busybox head -n 1
busybox dd if=f1 of=f4 bs=4 count=2 2>/dev/null
busybox cat f4
echo
busybox truncate -s 3 f4
busybox wc -c < f4
echo "== env yes which"
busybox yes | busybox head -n 2
busybox which busybox | busybox xargs busybox basename
echo "== pipeline boyut"
busybox seq 1 20000 | busybox wc -l
busybox seq 1 3000 | busybox sort -n | busybox tail -n 1
echo "== bitti"
