"""usage: train.py <name> <minutes> [<weights to go on from>]. Trains on data/train-*.npz + LibriSpeech + MUSAN; prints held-out results."""
import sys,glob,time,random,numpy as np,torch,soundfile as sf,os
from concurrent.futures import ThreadPoolExecutor
from model import *
name,minutes=sys.argv[1],float(sys.argv[2]); dev='cuda'; torch.set_num_threads(4); torch.manual_seed(1); rng=np.random.default_rng(1); os.nice(10)
def clips(kind):
    w=[];y=[];t=[]
    for f in sorted(glob.glob(f'data/{kind}-*.npz')+(glob.glob('data/train2-*.npz') if kind=='train' else [])):
        d=np.load(f); w+=np.split(d['wav'],np.cumsum(d['len'])[:-1]); y+=list(d['y']); t+=list(d['t'])
    return w,np.array(y),t
def pcm(f):
    try: a,r=sf.read(f,dtype='int16'); return a if r==16000 else None
    except Exception: return None
def long(files,cache,limit):
    if not os.path.exists(cache):  # written piece by piece, read back from disk: hours of sound don't fit in memory twice
        with open(cache+'.part','wb') as out, ThreadPoolExecutor(4) as ex:
            for i in range(0,min(len(files),limit),200):
                for x in ex.map(pcm,files[i:min(i+200,limit)]):
                    if x is not None and x.ndim==1: out.write(x.tobytes())
        os.rename(cache+'.part',cache)
    return np.memmap(cache,np.int16,'r')
tw,ty,_=clips('train'); pos=[w for w,y in zip(tw,ty) if y]; near=[w for w,y in zip(tw,ty) if not y]
sp=sorted(glob.glob('../dl/speech/**/*.flac',recursive=True))[:-20]; random.Random(1).shuffle(sp)
speech=long(sp,'data/speech.raw',13000)
mu=sorted(glob.glob('../dl/noise/**/*.wav',recursive=True))[:-1]; held=[f for i,f in enumerate(mu) if i%10==3]; mu=[f for i,f in enumerate(mu) if i%10!=3]
noise=long(mu,'data/noise.raw',900); noise_t=long(held,'data/noiset.raw',60)
print(f'{len(pos)} names, {len(near)} close ones, {len(speech)/16000/3600:.1f} h speech, {len(noise)/16000/3600:.1f} h noise and music',flush=True)
import warnings; warnings.filterwarnings('ignore'); L=48000
class Pool:
    """Minutes taken from a long file, a new one several times a second: drawing 3 s cuts from the file itself reads the disk in random jumps."""
    def __init__(s,src,blocks=150,block=960000):
        s.src=src; s.block=block; s.a=torch.empty(blocks,block,dtype=torch.int16,device=dev); s.r=random.Random(3)
        for i in range(blocks): s.fill(i)
        import threading; threading.Thread(target=s.run,daemon=True).start()
    def fill(s,i): k=s.r.randrange(0,len(s.src)-s.block); s.a[i]=torch.from_numpy(np.array(s.src[k:k+s.block])).to(dev)
    def run(s):
        while True: s.fill(s.r.randrange(len(s.a))); time.sleep(.15)
    def cut(s,n):
        i=torch.randint(0,len(s.a),(n,1),device=dev)*s.block+torch.randint(0,s.block-L,(n,1),device=dev)+torch.arange(L,device=dev)[None]
        return s.a.view(-1)[i].float()/32768
class Clips:
    """Short sounds back to back on the card."""
    def __init__(s,ws): s.a=torch.from_numpy(np.concatenate(ws)).to(dev); n=np.array([len(w) for w in ws]); s.n=torch.tensor(n,device=dev); s.o=torch.tensor(np.cumsum(n)-n,device=dev)
    def at(s,off):  # random ones, each starting at its sample `off`
        k=torch.randint(0,len(s.n),(len(off),),device=dev); i=torch.arange(L,device=dev)[None]-off[:,None]; on=(i>=0)&(i<s.n[k][:,None])
        return s.a[(s.o[k][:,None]+i).clamp(0,len(s.a)-1)].float()/32768*on
speech_g=Pool(speech); noise_g=Pool(noise); pos=Clips(pos); near=Clips(near)
def pad(ws,L):
    o=np.zeros((len(ws),L),np.int16)
    for i,w in enumerate(ws): w=w[:L]; o[i,:len(w)]=w
    return torch.from_numpy(o).to(dev).float()/32768
def cut(src,n,L): return src.cut(n)
def rooms(x):
    n,T=x.shape; m=8000; t=torch.arange(m,device=x.device)/16000; t60=torch.empty(n,1,device=x.device).uniform_(.08,.8); r=torch.randn(n,m,device=x.device)*torch.exp(-6.9*t/t60)
    r=r/r.pow(2).sum(1,keepdim=True).sqrt()*torch.empty(n,1,device=x.device).uniform_(0,1.1); r[:,0]=1; r[torch.rand(n)<.3,1:]=0
    return torch.fft.irfft(torch.fft.rfft(x,T+m)*torch.fft.rfft(r,T+m),T+m)[:,:T]
def colour(x):
    n,T=x.shape; f=torch.fft.rfft(x); k=torch.randn(n,1,9,device=x.device)*.35; g=torch.nn.functional.interpolate(k,size=f.shape[1],mode='linear')[:,0]; return torch.fft.irfft(f*torch.exp(g),T)
def warp(x):
    n,T=x.shape; s=torch.empty(n,1,device=x.device).uniform_(.9,1.12); g=(torch.arange(T,device=x.device)[None]*s); i=g.long().clamp(max=T-2); fr=(g-i).clamp(0,1); return torch.gather(x,1,i)*(1-fr)+torch.gather(x,1,i+1)*fr
rms=lambda x:x.pow(2).mean(1,keepdim=True).sqrt()+1e-5
def mix(x,quiet=False):
    n=len(x); x=rooms(colour(warp(x))); b=cut(noise_g,n,L); lvl=x.abs().amax(1,keepdim=True)*.25+1e-4; snr=torch.empty(n,1,device=dev).uniform_(-2,30); b=b/rms(b)*lvl*10**(-snr/20); b[torch.rand(n)<.15]=0
    x=x+b+torch.randn_like(x)*lvl*10**(-torch.empty(n,1,device=dev).uniform_(25,60)/20); return (x/x.abs().amax(1,keepdim=True).clamp(min=1e-4)*10**torch.empty(n,1,device=dev).uniform_(-2.2,0)).clamp(-1,1)
def batch(np_,nn_,ns,nm):
    off=torch.randint(3200,17000,(np_,),device=dev); p=pos.at(off)
    till=torch.where(torch.rand(np_,device=dev)<.3,(off-torch.randint(0,4000,(np_,),device=dev)).clamp(min=0),0)
    p=p+cut(speech_g,np_,L)*(torch.arange(L,device=dev)[None]<till[:,None])
    q=near.at(torch.randint(0,24000,(nn_,),device=dev))
    x=torch.cat([p,q,cut(speech_g,ns,L)]); m=cut(noise_g,nm,L)
    return torch.cat([mix(x),m*10**torch.empty(nm,1,device=dev).uniform_(-2,0)]),off/16000
front=Front().to(dev); net=Net().to(dev); opt=torch.optim.AdamW(net.parameters(),2e-3,weight_decay=1e-3); T0=time.time(); step=0; hard=None
if len(sys.argv)>3: net.load_state_dict(torch.load(sys.argv[3],map_location=dev))
P,N,S,M=192,192,384,64
def mask(f):  # SpecAugment
    n,b,t=f.shape; f=f.clone()
    for i in range(0,n,2):
        a=random.randrange(0,b-6); f[i,a:a+random.randrange(1,7)]=f[i].mean()
    return f
tt=lambda n:(torch.arange(n,device=dev)*3+5)*.01+.025
def stream(net,x):  # scores of one long sound
    net.eval()
    with torch.no_grad():
        o=[]
        for i in range(0,len(x),16000*600):
            c=torch.tensor(x[max(0,i-32000):i+16000*600].astype(np.float32)/32768)[None].to(dev); s=torch.sigmoid(net(front(c)))[0]; o.append(s[(66 if i else 0):].cpu())
    return torch.cat(o).numpy()
def events(s,th):
    n=0;q=0
    for v in np.flatnonzero(s>=th):
        if v>=q: n+=1;q=v+66
    return n
dv=np.concatenate([pcm(f) for f in sorted(glob.glob('../dl/dev/**/*.flac',recursive=True))]); testsets={k:clips(k) for k in('test','accent')}
old=[]
for f in sorted(glob.glob('../kws-first-test/pos/*.wav')):
    a,r=sf.read(f,dtype='float32'); a=np.interp(np.arange(0,len(a),r/16000),np.arange(len(a)),a); old.append((a*32000).astype(np.int16))
def check(final=False):
    net.eval(); torch.manual_seed(5); d=stream(net,dv); nt=stream(net,noise_t); R={}
    for k,(w,y,t) in {**testsets,'first':(old,np.ones(len(old)),None)}.items():
        for noisy in (0,1):
            s=[]
            for i in range(0,len(w),256):
                x=pad([np.concatenate([np.zeros(8000,np.int16),v])[:L] for v in w[i:i+256]],L); x=mix(x) if noisy else x
                with torch.no_grad(): s.append(torch.sigmoid(net(front(torch.cat([torch.zeros(len(x),8000,device=dev),x],1)))).amax(1).cpu())
            R[k,noisy]=(torch.cat(s).numpy(),y)
    for th in (.3,.5,.7,.85,.95):
        print(f'  sure {th}: '+' | '.join(f'{k}{" noisy" if n else ""} {100*(s[y==1]>=th).mean():.1f}%'+(f' (close ones {100*(s[y==0]>=th).mean():.1f}%)' if (y==0).any() else '') for (k,n),(s,y) in R.items())+f' | false in {len(dv)/57.6e6:.1f} h talk {events(d,th)}, in {len(noise_t)/57.6e6:.1f} h noise {events(nt,th)}',flush=True)
    net.train(); return R
while (time.time()-T0)<minutes*60:
    k=(time.time()-T0)/(minutes*60)
    for g in opt.param_groups: g['lr']=2e-3*min(1,step/200)*(.5+.5*math.cos(math.pi*k))+1e-5
    x,off=batch(P,N,S,M)
    if hard is not None and len(hard)>64:
        x[P+N:P+N+96]=mix(torch.tensor(hard[rng.integers(0,len(hard),96)].astype(np.float32)/32768).to(dev))
    o=net(mask(front(x))); t=tt(o.shape[1])[None]; p=o[:P]; since=t-off[:,None]; inside=(since>.45)&(since<1.7); early=since<.3
    up=p.masked_fill(~inside,-1e4).topk(3,1).values.mean(1); bce=torch.nn.functional.softplus
    loss=bce(-up).mean()+bce(p.masked_fill(~early,-1e4).amax(1)).mean()*.5
    n=o[P:]; hardest=n.topk(3,1).values.mean(1); loss=loss+2.5*bce(hardest).mean()+bce(n).mean()
    opt.zero_grad(); loss.backward(); torch.nn.utils.clip_grad_norm_(net.parameters(),2.); opt.step(); step+=1
    if step%1000==0:
        k0=int(rng.integers(0,len(speech)-16000*3600*8)); s=stream(net,speech[k0:k0+16000*3600*8]); net.train(); idx=np.flatnonzero(s>.15); hard=(k0+idx*480-24000) if len(idx) else None; 
        if hard is not None: hard=hard[(hard>0)&(hard<len(speech)-L)]; hard=np.stack([speech[h:h+L] for h in np.sort(rng.choice(hard,min(3000,len(hard)),replace=False))]) if len(hard) else None
        print(f'{time.time()-T0:.0f}s step {step} loss {loss.item():.3f} hard {0 if hard is None else len(hard)}',flush=True)
    if step in (20,100,300): print(f'{time.time()-T0:.0f}s step {step} loss {loss.item():.3f}',flush=True)
    if step%4000==0: check()
print('final',step); check(True); torch.save(net.state_dict(),f'{name}.pt'); print('rc=0')
