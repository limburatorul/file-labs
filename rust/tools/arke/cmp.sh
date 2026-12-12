# File Labs (WPF) and the Rust build, one run each in turn, N times: start-up, then the in-app steps
N=${1:-5}
for i in $(seq 1 $N); do
  powershell -NoProfile -File arke.ps1 -Mode flstart -Runs 1 -App ui | grep -v "^$"
  powershell -NoProfile -File flr.ps1 -Mode start -Runs 1 -Build dist
done
for i in $(seq 1 $N); do
  echo "--- wpf $i"; powershell -NoProfile -File arke.ps1 -Mode bench -What open -Runs 1 -App ui
  echo "--- rust $i"; powershell -NoProfile -File flr.ps1 -Mode bench -Runs 1 -Build dist
done
