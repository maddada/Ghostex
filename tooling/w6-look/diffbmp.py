# diffbmp.py <a.bmp> <b.bmp> <y from> <y to> [x from]   where two pictures of a window differ inside a strip: "x y width height pixels", or "none"
import struct,sys
def load(p):
    b=open(p,'rb').read(); off=struct.unpack_from('<I',b,10)[0]; w,h=struct.unpack_from('<ii',b,18); bpp=struct.unpack_from('<H',b,28)[0]//8; return b,off,w,abs(h),bpp,(w*bpp+3)//4*4,h>0
A,B=load(sys.argv[1]),load(sys.argv[2]); y0,y1=int(sys.argv[3]),int(sys.argv[4]); x0=int(sys.argv[5]) if len(sys.argv)>5 else 0; pts=[]
def px(I,x,y): b,off,w,h,n,s,up=I; o=off+((h-1-y) if up else y)*s+x*n; return b[o],b[o+1],b[o+2]
if A[2:4]!=B[2:4]: print('none sizes differ'); sys.exit()
for y in range(y0,min(y1,A[3])):
    for x in range(x0,A[2]):
        if max(abs(p-q) for p,q in zip(px(A,x,y),px(B,x,y)))>40: pts.append((x,y))
if len(pts)<8: print('none'); sys.exit()
xs=sorted(p[0] for p in pts); ys=sorted(p[1] for p in pts); print((xs[0]+xs[-1])//2,(ys[0]+ys[-1])//2,xs[-1]-xs[0]+1,ys[-1]-ys[0]+1,len(pts))
