"""Annotate a ROOT 6.40.04 fixed x/D,y/I metadata profile by wire sentinels.

C++ member offsets are used only inside the profile producer. No C++ memory
offset is exported. This checks serialized bytes, then emits wire offsets.
"""
from pathlib import Path
import sys
base = Path(sys.argv[1] if len(sys.argv)>1 else '/tmp') / 'froot-finish-profile'
d = base.with_suffix('.root').read_bytes()
records = []
def add(name, off, width, count=1):
    assert 0 <= off < len(d) and off + width*count <= len(d), name
    records.append((name, off, width, count))
def get(off,width): return int.from_bytes(d[off:off+width], 'big')
key=None
for line in base.with_suffix('.markers').read_text().splitlines():
    name,w,v,*extra=line.split()
    if name=='tree_key':key=(int(w),int(v),int(extra[0]));continue
    width,value=int(w),int(v)
    count=128 if '.fBasket' in name else 1
    needle=b''.join((value+i).to_bytes(width,'big') for i in range(count))
    assert d.count(needle)==1, (name,'sentinel sequence not unique')
    pos=d.index(needle)
    add(name,pos,width,count)
    if count>1:
        assert get(pos-1,1)==1
        add(name+'.present',pos-1,1)
    if name.endswith('fEntryNumber'):
        add(name.replace('fEntryNumber','fWriteBasket'),pos-4,4)
        assert get(pos-4,4)==127
        maxneedle=(128).to_bytes(4,'big')
        window=d[pos+8:pos+32]
        assert window.count(maxneedle)==1
        add(name.replace('fEntryNumber','fMaxBaskets'),pos+8+window.index(maxneedle),4)
assert d[:4]==b'root' and get(4,4)==64004
assert get(12,4)==len(d)
for name,off,width in [('file.version',4,4),('file.BEGIN',8,4),('file.END',12,4),('file.seekFree',16,4),('file.bytesFree',20,4),('file.nfree',24,4),('file.bytesName',28,4),('file.units',32,1),('file.compress',33,4),('file.seekInfo',37,4),('file.bytesInfo',41,4)]:add(name,off,width)
assert get(32,1)==4 and get(33,4)==0 and get(24,4)==1
seek,keylen,nbytes=key
assert get(seek,4)==nbytes and get(seek+14,2)==keylen
assert get(seek+18,4)==seek and get(seek+6,4)==nbytes-keylen
add('tree.key',seek,1,nbytes);add('tree.key.keylen',seek+14,2)
add('tree.class_version',seek+keylen+4,2)
assert get(seek+keylen+4,2)==20
assert get(seek+keylen,4)&0x3fffffff==nbytes-keylen-4
for name in ['x','y']:
    entry=next(off for n,off,_,_ in records if n==name+'.fEntryNumber')
    candidates=[p for p in range(entry-100,entry) if d[p:p+8]==bytes.fromhex('000d400000120001')]
    assert len(candidates)==1
    add(name+'.class_version',candidates[0],2)
directory=get(8,4)+get(28,4)
assert get(directory,2)==5 and get(directory+18,4)==get(8,4)
for name,rel in [('directory.bytesKeys',10),('directory.bytesName',14),('directory.seekDir',18),('directory.seekParent',22),('directory.seekKeys',26)]:add(name,directory+rel,4)
keys=get(directory+26,4)
assert get(keys,4)==get(directory+10,4)
keyslen=get(keys+14,2)
assert get(keys+keyslen,4)==1
assert get(keys+keyslen+4+18,4)==seek
add('directory.keylist',keys,1,get(keys,4))
add('directory.treeKeyCopy',keys+keyslen+4,1,keylen)
schema=get(37,4)
assert get(schema,4)==get(41,4)
add('schema.key',schema,1,get(41,4))
free=get(16,4);freekeylen=get(free+14,2)
assert get(free,4)==get(20,4) and get(free+freekeylen,2)==1
assert get(free+freekeylen+2,4)==len(d)
add('free.key',free,1,get(20,4));add('free.tailFirst',free+freekeylen+2,4);add('free.tailLast',free+freekeylen+6,4)
base.with_suffix('.offsets').write_text('# name absolute_byte_offset element_width element_count\n'+''.join(f'{n} {o} {w} {c}\n' for n,o,w,c in records))
print(f'PROFILE_ANNOTATED size={len(d)} tree_v20 branch_v13 slots=128 offsets={base.with_suffix(".offsets")}')
