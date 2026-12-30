(function(){
var IN='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/></svg>',OUT='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg>';
function el(t,c){var e=document.createElement(t);if(c)e.className=c;return e}
function frame(c){return c.querySelector("iframe")}
function post(c,m){var w=frame(c).contentWindow;w&&w.postMessage(m,"*")}
/* A drawing with a phone version of its own (a website) gets the width there is on a phone. */
function least(c){return "phone" in c.dataset&&innerWidth<640?0:+c.dataset.min||0}
function lay(c){var v=c._v,f=frame(c),room=v.clientWidth,w=c._w||Math.max(room,least(c)),wide=w>room+1,fit=c.dataset.size==="fit",s=fit?Math.min(1,room/w):1,h=+c.dataset.height||Math.min(c._h||120,9000);
f.style.width=wide?w+"px":"100%";f.style.transform=s<1?"scale("+s+")":"";f.style.height=h+"px";v.style.height=Math.ceil(h*s)+"px";
/* A frame that was scrolled before it is shrunk would keep its place and leave the drawing out of sight. */
v.style.overflow=!fit&&wide?"auto hidden":"clip";if(fit||!wide)v.scrollLeft=0;
var b=c._switch,what=fit?"Show it in real size":"Shrink it to fit";c._bar.hidden=!wide&&!c.dataset.name;b.hidden=!wide;b.innerHTML=fit?OUT:IN;b.title=what;b.setAttribute("aria-label",what);
/* Last: the bar and its button above the drawing move it down. */
c._thumb.place()}
/* A drawing first gets the width there is; only one that needs more gets more, three times at most (a drawing in vw grows with its frame and never ends): after that it scrolls inside its own frame. */
function hear(c,m){delete c.dataset.dead;c._ok=1;var room=c._v.clientWidth,now=Math.max(c._w||least(c),room);if(Math.abs(m[2]-now)>2)return;c._h=m[1];
if(m[0]>now+1){if((c._n=(c._n||0)+1)>3)post(c,{gxScroll:true});else c._w=Math.min(m[0],8000)}lay(c)}
/* The colours of the look a drawing asks for. The page is in one look at a time, so the other one is put on for the moment it takes to read it. */
var inks={};
/* A drawing can use the page's own colours by name, in dark and in light. */
var INK="--gx-bg --gx-surface --gx-raised --gx-line --gx-line-strong --gx-card-border --gx-fg --gx-muted --gx-accent --gx-good --gx-warn --gx-bad --chart-1 --chart-2 --chart-3 --chart-4 --chart-5 --chart-6 --font-sans --font-mono".split(" ");
function now(){return document.documentElement.getAttribute("data-gx-theme")||"dark"}
function read(t){if(inks[t])return inks[t];var d=document.documentElement,had=d.getAttribute("data-gx-theme"),own=now(),ink={},s;if(t!==own)d.setAttribute("data-gx-theme",t);s=getComputedStyle(d);INK.forEach(function(n){var v=s.getPropertyValue(n).trim();if(v)ink[n]=v});if(t!==own){if(had===null)d.removeAttribute("data-gx-theme");else d.setAttribute("data-gx-theme",had);look.takeRecords()}return inks[t]=ink}
function theme(c){var t=c.dataset.theme||now();post(c,{gxTheme:t,gxInk:read(t)});if(c.dataset.height)post(c,{gxScroll:true})}
function start(c){if(c._v)return;c._v=c.querySelector(".gx-canvas-view");c._thumb=window.gxHair(c._v);c.dataset.size=c.dataset.size||"real";
var bar=c._bar=el("div","gx-canvas-bar"),n=el("span"),k=c._switch=el("button","gx-canvas-switch");n.textContent=c.dataset.name||"";k.type="button";
k.onclick=function(){var v=c._v;if(c.dataset.size==="fit"){c.dataset.size="real";lay(c);c._thumb.still();v.scrollLeft=c._left||0}else{c._left=v.scrollLeft;c.dataset.size="fit";lay(c)}};bar.append(n,k);c.prepend(bar);lay(c);
setTimeout(function(){if(!c._ok&&c.getClientRects().length)c.dataset.dead=1},8000);
frame(c).addEventListener("load",function(){c._w=0;c._n=0;c._h=0;lay(c);theme(c);post(c,{gxAsk:1})});
var r=0;if(window.ResizeObserver)new ResizeObserver(function(){var w=c.clientWidth;if(!w||Math.abs(w-r)<1)return;r=w;c._w=0;c._n=0;lay(c);post(c,{gxAsk:1})}).observe(c);
/* Browsers pause a frame that is off screen, so its size can be out of date by the time it comes into view. */
if(window.IntersectionObserver)new IntersectionObserver(function(e){if(e.some(function(x){return x.isIntersecting}))post(c,{gxAsk:1})},{rootMargin:"300px"}).observe(c);theme(c);post(c,{gxAsk:1})}
function all(){return [].slice.call(document.querySelectorAll(".gx-canvas"))}
addEventListener("message",function(e){var m=e.data&&e.data.gxCanvas;if(!Array.isArray(m)||m.length!==3||!m.every(Number.isFinite))return;all().forEach(function(c){if(c._v&&frame(c).contentWindow===e.source)hear(c,m)})});
var look=new MutationObserver(function(){inks={};all().forEach(theme)});look.observe(document.documentElement,{attributes:true,attributeFilter:["data-gx-theme"]});
window.gxCanvas={start:function(){all().forEach(start)},lay:lay};window.gxCanvas.start();
})();
