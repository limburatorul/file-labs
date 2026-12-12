N=${1:-5}
for i in $(seq 1 $N); do
  echo "--- wpf $i"; powershell -NoProfile -File arke.ps1 -Mode bench -What open -Runs 1 -App ui | cut -f1-8
  echo "--- rust $i"; powershell -NoProfile -File flr.ps1 -Mode bench -Runs 1 -Build dist
done
