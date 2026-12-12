# Test files for the Rust build's self-test, in G:\fl-test\rs:  rsdata.py make | clean
import os, shutil, sys
B = r'G:\fl-test\rs'
def w(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, 'wb') as f: f.write(data)
if sys.argv[1] == 'clean':
    shutil.rmtree(B, ignore_errors=True)
else:
    shutil.rmtree(B, ignore_errors=True)
    a = os.path.join(B, 'a'); os.makedirs(os.path.join(B, 'b'))
    w(os.path.join(a, 'alpha.txt'), b'alpha\nline two\n')
    w(os.path.join(a, 'beta.txt'), b'beta\n')
    w(os.path.join(a, 'gamma.txt'), b'gamma gamma\n')
    w(os.path.join(a, 'delta.cs'), b'class Delta { }\n')
    w(os.path.join(a, 'big.bin'), os.urandom(40 * 1024 * 1024))
    dup = os.urandom(1024 * 1024)
    w(os.path.join(a, 'dup1.dat'), dup); w(os.path.join(a, 'dup2.dat'), dup); w(os.path.join(a, 'sub', 'dup3.dat'), dup)
    w(os.path.join(a, 'sub', 'x.txt'), b'x marks\n'); w(os.path.join(a, 'sub', 'y.txt'), b'why\n')
    photos = r'G:\fl-test\photos'
    pic = next((f for f in sorted(os.listdir(photos)) if f.lower().endswith(('.jpg', '.png'))), None) if os.path.isdir(photos) else None
    if pic: shutil.copy(os.path.join(photos, pic), os.path.join(a, 'pic' + os.path.splitext(pic)[1].lower()))
print(sys.argv[1], 'ok', os.listdir(os.path.join(B, 'a')) if sys.argv[1] != 'clean' else '')
