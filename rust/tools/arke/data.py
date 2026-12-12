# Test folders shaped like Arke's benchmarks, in G:\fl-test\arke:  data.py big | bin | clean
#   f100k    100,000 small files in one folder          small   20 files
#   bin\set  20 folders of 1,000 files, 124,000 bytes each (2.48 GB)
import os, shutil, sys, time
B = r'G:\fl-test\arke'
EXT = ['txt', 'jpg', 'pdf', 'docx', 'png', 'mp3', 'zip', 'cs', 'xlsx', 'mp4']


def big():
    d = os.path.join(B, 'f100k'); os.makedirs(d, exist_ok=True)
    for i in range(100000):
        with open(os.path.join(d, 'file-%06d.%s' % (i, EXT[i % len(EXT)])), 'wb') as f:
            f.write(b'x' * (16 + i % 200))
    d = os.path.join(B, 'small'); os.makedirs(d, exist_ok=True)
    for i in range(20):
        with open(os.path.join(d, 'note-%02d.txt' % i), 'wb') as f:
            f.write(b'note')


def bin_():
    buf = os.urandom(124000)
    for k in range(1, 21):
        d = os.path.join(B, 'bin', 'set', 'd%02d' % k); os.makedirs(d, exist_ok=True)
        for i in range(1000):
            with open(os.path.join(d, 'clip-%04d.bin' % i), 'wb') as f:
                f.write(buf)


t = time.time()
what = sys.argv[1]
if what == 'big': big()
elif what == 'bin': bin_()
elif what == 'clean': shutil.rmtree(B, ignore_errors=True)
print(what, 'done in %.1f s' % (time.time() - t))
