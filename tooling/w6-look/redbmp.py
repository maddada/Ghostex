# redbmp.py <file.bmp> [y0 y1]   where the red i stands: "x y size" of icon-sized reddish spots, biggest first. Only Python's own library
import sys, struct
b=open(sys.argv[1],'rb').read(); off,=struct.unpack_from('<I',b,10); w,h=struct.unpack_from('<ii',b,18); bpp,=struct.unpack_from('<H',b,28); n=bpp//8; row=(w*n+3)//4*4; H=abs(h); y0,y1=(int(sys.argv[2]),int(sys.argv[3])) if len(sys.argv)>3 else (0,H)
m=set()
for y in range(max(0,y0),min(H,y1)):
    s=off+(H-1-y if h>0 else y)*row; l=b[s:s+w*n]; R=l[2::n]; G=l[1::n]; B=l[0::n]
    for x,r in enumerate(R):
        if r>165 and r-G[x]>60 and r-B[x]>60 and abs(G[x]-B[x])<22: m.add((x,y))
best=[]
while m:
    p=m.pop(); st=[p]; pts=[]
    while st:
        x,y=st.pop(); pts.append((x,y))
        for d in range(-2,3):
            for e in range(-2,3):
                q=(x+d,y+e)
                if q in m: m.discard(q); st.append(q)
    xs=[p[0] for p in pts]; ys=[p[1] for p in pts]; W=max(xs)-min(xs)+1; V=max(ys)-min(ys)+1
    if 9<=W<=26 and 9<=V<=26 and abs(W-V)<=3: best.append((len(pts),(min(xs)+max(xs))//2,(min(ys)+max(ys))//2,W))
for t in sorted(best,reverse=True)[:6]: print(t[1],t[2],t[3])
