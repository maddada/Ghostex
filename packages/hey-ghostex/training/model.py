"""The listener: 40 log-mel bands every 10 ms -> small causal convolutions -> "was the name just said" every 30 ms.
packages/hey-ghostex (Rust) runs exactly this; export.py writes the weights and check vectors for it."""
import torch, torch.nn as nn, numpy as np, math
SR=16000; WIN=400; HOP=160; NFFT=512; BANDS=40; STRIDE=3; CH=96
def mel_matrix():
    hz=lambda m:700*(10**(m/2595)-1); mel=lambda h:2595*math.log10(1+h/700)
    pts=[hz(mel(60)+(mel(7600)-mel(60))*i/(BANDS+1)) for i in range(BANDS+2)]; f=np.arange(NFFT//2+1)*SR/NFFT
    m=np.zeros((BANDS,NFFT//2+1),np.float32)
    for b in range(BANDS):
        lo,c,hi=pts[b:b+3]; m[b]=np.maximum(0,np.minimum((f-lo)/(c-lo),(hi-f)/(hi-c)))
    return m
class Front(nn.Module):
    """[B,T] in -1..1 -> [B,40,F]; frame i covers samples i*160 .. i*160+400"""
    def __init__(s):
        super().__init__(); s.register_buffer('mel',torch.tensor(mel_matrix())); s.register_buffer('win',torch.hann_window(WIN,periodic=True))
    def forward(s,x):
        p=torch.fft.rfft(x.unfold(1,WIN,HOP)*s.win,NFFT).abs()**2
        return (torch.log(p@s.mel.T+1e-6)*.2+1).transpose(1,2)
class Block(nn.Module):
    def __init__(s,c,k,d):
        super().__init__(); s.pad=(k-1)*d; s.dw=nn.Conv1d(c,c,k,dilation=d,groups=c); s.b1=nn.BatchNorm1d(c); s.pw=nn.Conv1d(c,c,1); s.b2=nn.BatchNorm1d(c)
    def forward(s,x): return torch.relu(x+s.b2(s.pw(torch.relu(s.b1(s.dw(nn.functional.pad(x,(s.pad,0))))))))
class Net(nn.Module):
    def __init__(s,c=CH):
        super().__init__(); s.inp=nn.Conv1d(BANDS,c,6,stride=STRIDE); s.b=nn.BatchNorm1d(c)
        s.blocks=nn.ModuleList([Block(c,7,d) for d in (1,1,2,2,3,1)]); s.drop=nn.Dropout(.1); s.out=nn.Conv1d(c,1,1)
    def forward(s,f):  # output i has seen mel frames up to 3*i+5
        x=torch.relu(s.b(s.inp(f)))
        for b in s.blocks: x=b(x)
        return s.out(s.drop(x))[:,0]
RECEPTIVE=1+6*(1+1+2+2+3+1)  # outputs: 61*30 ms = 1.83 s
if __name__=='__main__':
    n=Net(); print(sum(p.numel() for p in n.parameters()),'weights', RECEPTIVE*.03,'s'); print(n(Front()(torch.zeros(1,32000))).shape)
