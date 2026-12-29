#!/usr/bin/env python3
# A stand-in Claude Code for the W1077 test servers.
import sys,json,uuid,os,time,threading
R=os.environ.get('RIGLOG','/home/madda/.local/share/agent-work/Ghostex/gx-air/rig')
a=sys.argv[1:]
def log(kind,x): open(R+'/received.log','a').write(json.dumps({"at":round(time.time(),2),"kind":kind,"x":x})+'\n')
if '--version' in a or '-v' in a: print('2.1.330 (Claude Code)'); sys.exit()
if a[:2]==['auth','status']: print(json.dumps({"loggedIn":True,"authMethod":"claude.ai","apiProvider":"firstParty","email":"baker@example.com","subscriptionType":"max"})); sys.exit()
sid=a[a.index('--resume')+1] if '--resume' in a else (a[a.index('--session-id')+1] if '--session-id' in a else str(uuid.uuid4()))
lk=threading.Lock(); stop=threading.Event(); 
def out(o):
    with lk: sys.stdout.write(json.dumps(o)+'\n'); sys.stdout.flush()
def init(): out({"type":"system","subtype":"init","session_id":sid,"cwd":os.getcwd(),"model":"claude-opus-5-6","tools":["Bash"],"mcp_servers":[],"permissionMode":"default","slash_commands":[],"apiKeySource":"none","uuid":str(uuid.uuid4())})
def msg(c,why="end_turn"):
    tr("assistant",c,_why=why); out({"type":"assistant","session_id":sid,"uuid":str(uuid.uuid4()),"parent_tool_use_id":None,"message":{"id":"msg_"+uuid.uuid4().hex[:12],"type":"message","role":"assistant","model":"claude-opus-5-6","content":c,"stop_reason":None,"usage":{"input_tokens":10,"output_tokens":5}}})
def result(err=False): out({"type":"result","subtype":"error_during_execution" if err else "success","is_error":err,"session_id":sid,"num_turns":1,"duration_ms":900,"duration_api_ms":800,"result":"Done.","total_cost_usd":0,"usage":{"input_tokens":10,"output_tokens":5},"uuid":str(uuid.uuid4())})
import queue,re
DIAGRAM='The order goes like this:\n\n```mermaid\nflowchart LR\n  A[Order] --> B{In stock?}\n  B -->|Yes| C[Bake]\n  B -->|No| D[Tell the customer]\n```\n\nThe price is $p = \\frac{n \\cdot c}{1 - m}$, and over a week:\n\n$$\\sum_{i=1}^{7} n_i \\cdot p_i$$\n'
last=[None]
def tr(kind,content,_why="end_turn",**k):
    d=os.path.expanduser('~/.claude/projects/'+re.sub(r'[^A-Za-z0-9]','-',os.getcwd())); os.makedirs(d,exist_ok=True)
    u=str(uuid.uuid4()); n=time.time(); m={"role":kind,"content":content}
    if kind=='assistant': m.update(id="msg_"+u[:12],type="message",model="claude-opus-5-6",stop_reason=_why,usage={"input_tokens":10,"output_tokens":5})
    open(d+'/'+sid+'.jsonl','a').write(json.dumps(dict(k,parentUuid=last[0],isSidechain=False,userType="external",cwd=os.getcwd(),sessionId=sid,version="2.1.330",type=kind,message=m,uuid=u,timestamp=time.strftime('%Y-%m-%dT%H:%M:%S',time.gmtime(n))+'.%03dZ'%(n%1*1000)))+'\n'); last[0]=u
def history():
    # Many turns of made-up work: text, code, tables and tool calls, an hour apart from now backwards.
    import random; random.seed(7); W="fix the session list when a worker reports its build result and the browser pane opens again after sleep while tokens stream into render cache layout index".split()
    P=lambda n:" ".join(random.choice(W) for _ in range(n)); t=time.time()-86400; d=os.path.expanduser('~/.claude/projects/'+re.sub(r'[^A-Za-z0-9]','-',os.getcwd())); os.makedirs(d,exist_ok=True); f=open(d+'/'+sid+'.jsonl','a')
    def put(kind,content,why="end_turn"):
        nonlocal t; t+=12; u=str(uuid.uuid4()); m={"role":kind,"content":content}
        if kind=='assistant': m.update(id="msg_"+u[:12],type="message",model="claude-opus-5-6",stop_reason=why,usage={"input_tokens":10,"output_tokens":5})
        f.write(json.dumps(dict(parentUuid=last[0],isSidechain=False,userType="external",cwd=os.getcwd(),sessionId=sid,version="2.1.330",type=kind,message=m,uuid=u,timestamp=time.strftime('%Y-%m-%dT%H:%M:%S',time.gmtime(t))+'.000Z'))+'\n'); last[0]=u
    for n in range(200):
        put('user',f"Request {n}: "+P(30))
        for k in range(4):
            c="toolu_"+uuid.uuid4().hex[:16]; put('assistant',[{"type":"text","text":P(20)},{"type":"tool_use","id":c,"name":"Bash","input":{"command":"cargo test "+random.choice(W),"description":P(5)}}],"tool_use"); put('user',[{"type":"tool_result","tool_use_id":c,"content":"\n".join(P(10) for _ in range(12))}])
        put('assistant',[{"type":"text","text":f"## {P(4)}\n\n{P(50)} `{P(2)}` **{P(3)}**.\n\n- {P(12)}\n- {P(9)}\n\n```rust\nfn {random.choice(W)}(x: u32) -> u32 {{\n    x + {n}\n}}\n```\n\n| a | b |\n|---|---|\n| {P(2)} | {P(3)} |\n"}])
    f.close()
if 'stream-json' not in a:
    import termios,tty,select
    fd=0; old=termios.tcgetattr(fd); tty.setraw(fd); text=""; done=[]
    def o(x): os.write(1,x.encode())
    def draw():
        w=os.get_terminal_size().columns; ls=text.split("\n")
        o("\x1b[2J\x1b[H\x1b[1mClaude Code\x1b[0m v2.1.330\r\n\r\n"+"".join("\u276f "+d.replace("\n","\r\n  ")+"\r\n\r\n\u23fa Done.\r\n\r\n" for d in done[-3:])+"\u2500"*w+"\r\n\u276f "+"\r\n  ".join(ls)+"\r\n"+"\u2500"*w+"\r\n  ? for shortcuts\r\n")
        o("\x1b[%dA\r\x1b[%dC"%(3,2+len(ls[-1])))
    log('start-tty',a[-6:]); time.sleep(.5); o("\x1b[?2004h"); draw()
    try:
        while True:
            if not select.select([fd],[],[],.3)[0]: continue
            g=os.read(fd,65536)
            if not g or g==b"\x04": break
            x=g.decode('utf-8','replace'); log('keys',x)
            whole="\x1b[200~" in x; x=x.replace("\x1b[200~","").replace("\x1b[201~","")
            if x.startswith("\x1b"): continue
            for ch in x:
                if ch=="\r" and not whole:
                    if text.strip(): log('user',text); ('ong history' in text and history()); tr('user',text); tr('assistant',[{"type":"text","text":DIAGRAM if 'diagram' in text else "Done."}]); done.append(text)
                    text=""
                elif ch in "\x15\x03": text=""
                elif ch=="\x7f": text=text[:-1]
                elif ch>=" " or ch in "\n\r": text+=ch.replace("\r","\n")
            draw()
    finally: termios.tcsetattr(fd,termios.TCSADRAIN,old)
    sys.exit()
q=queue.Queue()
def work():
    while True:
        t=q.get(); stop.clear(); init(); ('ong history' in t and history()); tr('user',t)
        if 'eploy the' in t:
            u="toolu_"+uuid.uuid4().hex[:16]; i={"command":"git push --force origin main","description":"Push to main"}
            msg([{"type":"tool_use","id":u,"name":"Bash","input":i}],"tool_use"); time.sleep(float(os.environ.get('ASKWAIT','0')) or 0)
            out({"type":"control_request","request_id":"ask-"+u,"request":{"subtype":"can_use_tool","tool_name":"Bash","input":i,"tool_use_id":u}}); stop.wait(7200); result(True)
        elif 'ount the loaves' in t:   # works on through an update: a line every 4 seconds, up to 20 minutes
            open(R+'/worker','w').write(str(os.getpid()))
            for n in range(1,301):
                msg([{"type":"text","text":"Loaf %d is baked."%n}],"tool_use"); open(R+'/loaves','w').write(str(n))
                if stop.wait(4): break
            result()
        elif 'efactor' in t:
            msg([{"type":"text","text":"I'm moving the checkout code into its own module."}],"tool_use"); msg([{"type":"tool_use","id":"toolu_"+uuid.uuid4().hex[:16],"name":"Bash","input":{"command":"bun test checkout","description":"Run the checkout tests"}}],"tool_use")
            stop.wait(7200); log('stopped',''); result(True)
        elif 'Post the file ' in t:
            f=t.split('Post the file ')[1].split()[0]; time.sleep(.5); msg([{"type":"text","text":open(f).read()}]); result()
        elif 'Ask me for: ' in t and 'wait for the paper' not in t:
            import subprocess
            label,reason=(t.split('Ask me for: ')[1].split('\n')[0].split(' | ')+[''])[:2]; reason=reason.split('\n<ghostex')[0].strip()
            msg([{"type":"text","text":"I'll ask for it in a private card."}],"tool_use")
            c=["ghostex","secret","request","--label",label.strip(),"--reason",reason,"--timeout-minutes","60"]
            def run():
                r=subprocess.run(c,capture_output=True,text=True); log('secret:'+label,r.stdout+r.stderr)
                a=json.loads(r.stdout) if r.stdout.strip().startswith("{") else {}
                if a.get("status")=="replied" and 'old one' in a.get("reply",""):
                    w=subprocess.run(["ghostex","secret","withdraw",a["id"]],capture_output=True,text=True); log('withdraw:'+label,w.stdout+w.stderr)
                    msg([{"type":"text","text":"I'll use the old key, so I closed the request."}]); return result()
                if a.get("status")=="replied":
                    c[c.index("--reason")+1]="You find it in the photo storage's settings, under Keys. Copy the one named Cake shop."
                    return run()
                msg([{"type":"text","text":"The card answered: "+a.get("status","?")}]); result()
            threading.Thread(target=run,daemon=True).start()
        else:
            time.sleep(1); msg([{"type":"text","text":DIAGRAM if 'diagram' in t else "Done. The orders page now shows the newest order first."}]); result()
threading.Thread(target=work,daemon=True).start()
log('start',a[-6:])
for line in sys.stdin:
    try: m=json.loads(line)
    except Exception: continue
    if m.get('type')=='control_request':
        s=m['request'].get('subtype'); r={}
        if s=='interrupt': log('interrupt',''); stop.set()
        if s=='initialize': r={"commands":[],"agents":[],"models":[{"value":"opus","displayName":"Opus 5.6","description":""}],"account":{"email":"baker@example.com","subscriptionType":"max"},"output_style":"default","available_output_styles":["default"]}
        out({"type":"control_response","response":{"subtype":"success","request_id":m['request_id'],"response":r}})
    elif m.get('type')=='control_response': log('answer',m.get('response')); stop.set()
    elif m.get('type')=='user':
        c=m['message']['content']; t=c if isinstance(c,str) else ' '.join(p.get('text','<'+p.get('type','?')+'>') for p in c)
        log('user',t); out(dict(m,session_id=sid)) if False else None; q.put(t)
