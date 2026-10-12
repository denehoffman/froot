"""Scratch framing check; this is not evidence of a Rust writer."""
import pathlib, struct
d=bytearray(pathlib.Path('/tmp/froot-finish-profile.root').read_bytes())
def patch(off,value,width):d[off:off+width]=int(value).to_bytes(width,'big',signed=True)
def basket(name,width,values):
 seek=len(d); raw=b''.join(struct.pack('>d' if width==8 else '>i',v) for v in values)
 def string(s):return bytes([len(s)])+s.encode()
 header=struct.pack('>ihIIhhqq',70+len(raw),1004,len(raw),0x9b3f2001,70,0,seek,100)
 header+=string('TBasket')+string(name)+string('events')
 header+=struct.pack('>hiiiiB',3,32000,width,len(values),70+len(raw),0)
 assert len(header)==70
 d.extend(header+raw);return seek,70+len(raw)
for name,width,write,entrynum,entries,tot,zip_,bytearr,entryarr,seekarr in [
 ('x',8,652,656,687,703,711,876,1389,2414),
 ('y',4,3497,3501,3532,3548,3556,3713,4226,5251)]:
 values=[i+.5 if name=='x' else i+10 for i in range(3)]
 seek,size=basket(name,width,values)
 for off,w in [(bytearr,4),(entryarr,8),(seekarr,8)]:d[off:off+128*w]=bytes(128*w)
 patch(bytearr,size,4);patch(entryarr+8,3,8);patch(seekarr,seek,8)
 for off,value,w in [(write,1,4),(entrynum,3,8),(entries,3,8),(tot,size,8),(zip_,size,8)]:patch(off,value,w)
for off,val in [(432,3),(440,176),(448,176),(456,0)]:patch(off,val,8)
patch(12,len(d),4);patch(21196,len(d),4)
pathlib.Path('/tmp/froot-finish-layout-check.root').write_bytes(d)
