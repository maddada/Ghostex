"""Synthetic voices saying "Hey Ghostex" (pos), things that sound close (near). 16 kHz mono int16 npz shards.
usage: gen.py <set>  ; sets: train (LibriTTS, VCTK speakers not held out), train2 (the same speakers, with the sounds
of the name that many accents drop or change), test (held-out speakers), accent (l2arctic, test only: CC BY-NC)"""
import sys, os, random, json, numpy as np
os.environ['OMP_NUM_THREADS']='1'
from concurrent.futures import ProcessPoolExecutor
from scipy.signal import resample_poly
V='../dl/voices/'
NAMES=["Hey Ghostex","Hey, Ghostex","Hey Ghost ex","Hey Ghost-ex","Hey Ghosteks","Hey Ghostecks","Hey Ghost X","Hay Ghostex","Hey Gostex","hey ghostex!","Hey Ghostex?"]
AFTER=["","",""," In the Maestro project, the login page is broken."," Tell the feedback coordinator to answer the newest bug."," Move this panel to the left."," The save button is too small."," Look at this."," Can you start a new thread?"," What's the status of the release?"," Make the title bold, over."," Please check the logs."," I want this page to be faster."," Open the board."," This should be red."," We need to fix that crash."," Add dark mode here."]
NEAR=["Hey ghost.","Hey ghosts, come here.","Hey, go to Texas.","Hey, go text him.","Hey Google.","Hey Google, what's the weather?","Hey Siri.","Hey Alexa.","Hey guest, welcome.","Hey, guess what.","Hey, goes to show.","Hey Codex.","Hey Vortex.","Hey Cortex, wake up.","Hey latex gloves.","Hey, the toast exploded.","Hey, most text is fine.","Hey, both extensions.","Hey, that's gross.","Hey Gus, text me.","Ghostex.","Ghostex is open.","I opened Ghostex yesterday.","Ghostex has a new update.","In Ghostex, press the button.","Restart Ghostex, please.","They go to Texas every year.","The ghost exits through the wall.","He's a ghost expert.","A ghost ex boyfriend.","The ghost text is grey.","Hey ghost writer.","Hey ghosting is rude.","Say, ghosts exist.","They host X parties.","Hey, host exits.","Hey coast exit.","Hey, post X is live.","Hey, close text.","Okay Ghostex.","Hey everyone.","Hey, how's it going?","Hey Jude.","Hey, go.","Hey Joe Stax.","Hey, go stack the boxes.","Hey, go, next.","Hey, no stress.","They ghosted.","Hey, those texts.","Hey Postgres.","Hey, Jest tests.","Hey, ghost checks."]
NAMES2=["Ey Ghostex","Hey Kostex","Hey Gostix","Hey Goss tex","Hey Gostess","Hey Goas tex","Hay Gustex","Hey Gosteck","Hey Gos-tek","Hey Goh-steks","Heh Ghostex","Hey Gosu teks","Hey Gowstecks","Hey Gostax","Hey Gotex"]
NEAR2=["Hey, go to tech support.","Hey, ghost text.","Hey, go test it.","Hey, cost is extra.","Hey, go text Rex.","Hey, gold is expensive.","Hey, close the tabs.","Hey, goats.","Hey Costco.","Hey, coast is clear.","Hey, most of it.","Hey, go stay there.","Hey, ghosts text me.","Hey Gustav.","Hey, just checks.","They ghost everyone.","Hey, go start it."]
AFTER2=[""," Move this panel to the left."," Look at this page."," Over there, the button is red.",""]
def plan(kind):
    r=random.Random({'train':1,'test':2,'accent':3,'train2':11}[kind]); out=[]; names,near,after=(NAMES2,NEAR2,AFTER2) if kind=='train2' else (NAMES,NEAR,AFTER)
    if kind=='train2': voices=[(v,[s for s in range(n) if s%10!=7],3,2) for v,n in (('en_US-libritts_r-medium',904),('en_GB-vctk-medium',109))]
    elif kind=='accent': voices=[('en_US-l2arctic-medium',range(24),14,8),('en_US-arctic-medium',range(18),6,4)]
    else:
        held=lambda s:s%10==7
        want=(lambda s:held(s)) if kind=='test' else (lambda s:not held(s))
        n=(2,3) if kind=='test' else (7,6)
        voices=[('en_US-libritts_r-medium',[s for s in range(904) if want(s)],*n),('en_US-libritts-high',[s for s in range(904) if want(s)],1 if kind=='test' else 2,1),('en_GB-vctk-medium',[s for s in range(109) if want(s)],6 if kind=='test' else 24,6 if kind=='test' else 16)]
    for v,sp,p,n in voices:
        for s in sp:
            for i in range(p): out.append((v,s,1,r.choice(names)+(r.choice(after) if i%2 else ''),r.uniform(.75,1.35),r.uniform(.4,.9),r.uniform(.5,1.1)))
            for i in range(n): out.append((v,s,0,r.choice(near),r.uniform(.8,1.3),r.uniform(.4,.9),r.uniform(.5,1.1)))
    r.shuffle(out); return out
def work(a):
    kind,k,items=a
    if os.path.exists(f'data/{kind}-{k:03}.npz'): return len(items)
    import onnxruntime as ort; from piper import PiperVoice, SynthesisConfig
    from piper.config import PiperConfig
    so=ort.SessionOptions(); so.intra_op_num_threads=1; so.inter_op_num_threads=1
    cache={}; wav=[];lab=[];txt=[]
    for v,s,y,t,ls,ns,nw in items:
        if v not in cache:
            cache[v]=PiperVoice(config=PiperConfig.from_dict(json.load(open(V+v+'.onnx.json'))),session=ort.InferenceSession(V+v+'.onnx',so,providers=['CPUExecutionProvider']))
        try: c=list(cache[v].synthesize(t,SynthesisConfig(speaker_id=s,length_scale=ls,noise_scale=ns,noise_w_scale=nw)))
        except Exception as e: print(v,s,t,e,flush=True); continue
        a=np.concatenate([x.audio_float_array for x in c]); a=resample_poly(a,320,441) if c[0].sample_rate==22050 else a
        e=np.abs(a)>.02*max(np.abs(a).max(),1e-6); i=np.argmax(e); a=a[max(0,i-160):len(a)-np.argmax(e[::-1])+800]
        a=a[:int(16000*4)]; wav.append((np.clip(a,-1,1)*32000).astype(np.int16)); lab.append(y); txt.append(f'{v[6:14]}|{s}|{t}')
    np.savez(f'data/{kind}-{k:03}.npz',wav=np.concatenate(wav),len=np.array([len(w) for w in wav]),y=np.array(lab),t=np.array(txt)); return len(wav)
if __name__=='__main__':
    os.makedirs('data',exist_ok=True); os.nice(19)
    kind=sys.argv[1]; items=plan(kind); 
    if len(sys.argv)>2: items=items[:int(sys.argv[2])]
    n=125; js=[(kind,i//n,items[i:i+n]) for i in range(0,len(items),n)]
    print(kind,len(items),flush=True)
    with ProcessPoolExecutor(5) as ex: print('made',sum(ex.map(work,js)),flush=True)
    print('rc=0')
