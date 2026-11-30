import sys, zlib, struct
d = open(sys.argv[1], 'rb').read()
# Windows Compression API container: 24-byte header, then blocks [u32 size][CK + deflate]
magic, = struct.unpack_from('<I', d, 0)
usize, = struct.unpack_from('<Q', d, 8)
off = 24; out = b''; prev = b''
while off < len(d):
    bsize, = struct.unpack_from('<I', d, off); off += 4
    blk = d[off:off+bsize]; off += bsize
    assert blk[:2] == b'CK', blk[:4]
    do = zlib.decompressobj(-15, zdict=prev[-32768:]) if prev else zlib.decompressobj(-15)
    chunk = do.decompress(blk[2:]); out += chunk; prev = chunk
print(hex(magic), usize, len(out), file=sys.stderr)
sys.stdout.write(out.decode())
