"""usage: export.py <name.pt> <out.bin> <check dir>
Folds the batch norms into the layers before them and writes every tensor in net.rs's order as little-endian
half floats. The check dir gets test sounds (<n>.raw, 16 kHz mono s16) and expected.txt: each one's best score as Python hears it."""
import sys,os,glob,numpy as np,torch
from model import *
net=Net(); net.load_state_dict(torch.load(sys.argv[1],map_location='cpu')); net.eval()
def fold(conv,bn):
    g=(bn.weight/torch.sqrt(bn.running_var+bn.eps)).detach(); w=conv.weight.detach()*g[:,None,None]; b=(conv.bias.detach()-bn.running_mean)*g+bn.bias.detach(); return w,b
out=[]; w,b=fold(net.inp,net.b); out+=[w.permute(0,2,1),b]           # [out][frame][band]
for k in net.blocks:
    w,b=fold(k.dw,k.b1); out+=[w[:,0],b]; w,b=fold(k.pw,k.b2); out+=[w[:,:,0],b]
out+=[net.out.weight.detach()[0,:,0],net.out.bias.detach()]
flat=np.concatenate([t.numpy().reshape(-1) for t in out]).astype('<f2'); flat.tofile(sys.argv[2]); print(len(flat),'numbers',os.path.getsize(sys.argv[2]),'bytes, largest',abs(flat).max())
d=sys.argv[3]; os.makedirs(d,exist_ok=True); front=Front(); lines=[]; n=0
for f in ('test','accent'):
    z=np.load(sorted(glob.glob(f'data/{f}-*.npz'))[0]); ws=np.split(z['wav'],np.cumsum(z['len'])[:-1])
    for i in list(np.flatnonzero(z['y']==1)[:20])+list(np.flatnonzero(z['y']==0)[:20]):
        x=np.concatenate([np.zeros(32000,np.int16),ws[i],np.zeros(8000,np.int16)]); x.tofile(f'{d}/{n}.raw')
        with torch.no_grad(): s=torch.sigmoid(net(front(torch.tensor(x.astype(np.float32)/32768)[None]))).max().item()
        lines.append(f'{n} {int(z["y"][i])} {s:.5f}'); n+=1
open(f'{d}/expected.txt','w').write('\n'.join(lines)+'\n'); print(n,'sounds to compare')
