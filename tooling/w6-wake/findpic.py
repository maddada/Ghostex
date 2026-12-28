# findpic.py <screen.bmp> <smallest> <largest>   where the made-up checker picture stands: "x y w h" of its middle and size, lowest first. Only Python's own library
import sys, struct
b=open(sys.argv[1],'rb').read(); lo,hi=int(sys.argv[2]),int(sys.argv[3]); off,=struct.unpack_from('<I',b,10); w,h=struct.unpack_from('<ii',b,18); bpp,=struct.unpack_from('<H',b,28); n=bpp//8; row=(w*n+3)//4*4; H=abs(h); S=3; m=set()
for y in range(0,H,S):
    s=off+(H-1-y if h>0 else y)*row; l=b[s:s+w*n]
    for x in range(0,w,S):
        B,G,R=l[x*n],l[x*n+1],l[x*n+2]
        if 85<=G<=155 and ((R>=170 and abs(G-125)<40) or (R<=85 and G-R>25)): m.add((x//S,y//S))
res=[]
while m:
    p=m.pop(); st=[p]; pts=[p]
    while st:
        x,y=st.pop()
        for d in range(-2,3):
            for e in range(-2,3):
                q=(x+d,y+e)
                if q in m: m.discard(q); st.append(q); pts.append(q)
    xs=[p[0]*S for p in pts]; ys=[p[1]*S for p in pts]; W=max(xs)-min(xs)+S; V=max(ys)-min(ys)+S
    if lo<=W<=hi and lo<=V<=hi and len(pts)*S*S>W*V*.6: res.append(((min(ys)+max(ys))//2,(min(xs)+max(xs))//2,W,V))
for t in sorted(res,reverse=True)[:5]: print(t[1],t[0],t[2],t[3])
