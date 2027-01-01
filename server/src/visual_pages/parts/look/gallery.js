(function(){
var A='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="';
function el(t,c,x){var e=document.createElement(t);if(c)e.className=c;if(x)e.textContent=x;if(t==="button")e.type="button";return e}
/* The preview stays behind the picture until it is there, and comes back when it can't be had. An online copy brings its pictures another way (online_page.js). */
function load(f){var m=f.querySelector("img[data-gx-full]");if(!m||m._got)return;m._got=1;if(window.gxPicture&&window.gxPicture(m))return;/* A phone gets a copy of its own size (phone_pictures.rs). */var a=m.getAttribute("data-gx-near")||m.getAttribute("data-gx-full"),was=m.src;if(!a)return;
m.style.background="url("+was+") center/contain no-repeat";m.onload=function(){m.style.background=""};m.onerror=function(){m.onerror=null;m.style.background="";m.src=was;m._got=0};m.loading="eager";m.src=a}
/* One picture has nothing to step through: gallery.css leaves out the arrows, the count, the small ones and See all. */
function start(g){if(g._t)return;var t=g._t=g.querySelector(".gx-gallery-track"),figs=[].slice.call(t.children),at=0,stage=t.parentNode,one=figs.length<2;if(one)g.dataset.one="";
var p=el("button","gx-gallery-step gx-gallery-prev"),n=el("button","gx-gallery-step gx-gallery-next");p.innerHTML=A+'M15 5l-7 7 7 7"/></svg>';n.innerHTML=A+'M9 5l7 7-7 7"/></svg>';p.setAttribute("aria-label","Previous picture");n.setAttribute("aria-label","Next picture");stage.append(p,n);
var foot=el("div","gx-gallery-foot"),name=el("span","gx-gallery-name"),count=el("span","gx-gallery-count"),every=el("button","gx-button gx-gallery-every"),pick=el("button","gx-button");name.setAttribute("aria-live","polite");foot.append(name,count,pick,every);stage.after(foot);
var strip=el("div","gx-gallery-strip"),small=figs.map(function(f,i){var b=el("button"),m=el("img");var film=f.querySelector("video");m.src=(film?film.poster:(f.querySelector("img")||{}).src)||"data:image/gif;base64,R0lGODlhAQABAAAAACw=";if(film)b.dataset.film="";m.alt="";m.loading="lazy";b.setAttribute("aria-label",(f.dataset.name||"Picture")+", "+(i+1)+" of "+figs.length);b.append(m);b.onclick=function(){delete g.dataset.all;go(i,"instant");show(i)};strip.append(b);return b});foot.after(strip);var bar=!one&&window.gxHair&&window.gxHair(strip);
function go(i,how){i=Math.max(0,Math.min(figs.length-1,i));t.scrollTo({left:figs[i].offsetLeft-t.offsetLeft,behavior:how||"smooth"})}
function show(i){at=i;bring();name.textContent=figs[i].dataset.name||"";count.textContent=(i+1)+" of "+figs.length;p.disabled=i===0;n.disabled=i===figs.length-1;small.forEach(function(b,j){b.setAttribute("aria-current",j===i)});if(bar)bar.still();
var b=small[i];if(!("all" in g.dataset))strip.scrollTo({left:b.offsetLeft-strip.offsetLeft-(strip.clientWidth-b.clientWidth)/2,behavior:"smooth"});draw();figs.forEach(function(f,j){var v=f.querySelector("video");if(v&&j!==i&&!v.paused)v.pause()})}
function draw(){var on="picked" in small[at].dataset,k=small.filter(function(b){return "picked" in b.dataset}).length;pick.hidden=!("pick" in g.dataset);pick.textContent=on?"Picked":"Pick";pick.setAttribute("aria-pressed",on);every.textContent="all" in g.dataset?"One at a time":"See all";small.forEach(function(b){if(!("pick" in g.dataset))delete b.dataset.picked});g.dispatchEvent(new CustomEvent("gx-gallery-picks",{detail:k}))}
/* CDXC:LivePages 2026-12-30 DECISION: Ghostex PM: load only the shown picture and the two on each side, never the whole gallery (mobile data, shared pages too). So an <img> starts as its small preview, and its real address waits in data-gx-full: a browser fetches a lazy picture much further ahead. The app's picture viewers read data-gx-full. */
function bring(){if(g._near)figs.slice(Math.max(0,at-2),at+3).forEach(load)}
g._come=function(){g._near=1;bring()};
g._draw=draw;pick.onclick=function(){var b=small[at];if("picked" in b.dataset)delete b.dataset.picked;else b.dataset.picked="";draw()};
every.onclick=function(){if("all" in g.dataset){delete g.dataset.all;go(at,"instant")}else g.dataset.all="";show(at)};
p.onclick=function(){go(at-1)};n.onclick=function(){go(at+1)};if(!one){t.tabIndex=0;t.setAttribute("role","group");t.setAttribute("aria-label","Pictures, use the arrow keys")}t.addEventListener("keydown",function(e){var d=e.key==="ArrowRight"?1:e.key==="ArrowLeft"?-1:0;if(d){e.preventDefault();go(at+d)}});
/* CDXC:LivePages 2026-12-30 DECISION: User: "allow grab and drag on it, also make the arrows go away when i stop moving my mouse on the image pls (after 3s)". The app's large view does the same (visual_page_modal/page_script.js). A finger scrolls the pictures by itself. */
var idle=0;function moved(){stage.classList.add("gx-moved");clearTimeout(idle);idle=setTimeout(function(){if(stage.querySelector(".gx-gallery-step:hover"))moved();else stage.classList.remove("gx-moved")},3000)}
stage.addEventListener("pointermove",function(e){if(!one&&e.pointerType==="mouse")moved()});stage.addEventListener("pointerleave",function(){clearTimeout(idle);stage.classList.remove("gx-moved")});
var held=null,settle=0;function loose(on){clearTimeout(settle);if(on)t.classList.add("gx-held");else settle=setTimeout(function(){t.classList.remove("gx-held")},450)}
t.addEventListener("dragstart",function(e){e.preventDefault()});
t.addEventListener("pointerdown",function(e){if(!one&&e.pointerType==="mouse"&&!e.button&&!e.target.closest("video,a,button"))held={id:e.pointerId,x:e.clientX,left:t.scrollLeft,at:at,time:performance.now(),far:false}});
t.addEventListener("pointermove",function(e){if(!held||e.pointerId!==held.id)return;var by=e.clientX-held.x;if(!held.far){if(Math.abs(by)<4)return;held.far=true;t.setPointerCapture(held.id);loose(true)}t.scrollLeft=held.left-by});
function let_go(e){var h=held;if(!h||e.pointerId!==h.id)return;held=null;if(!h.far)return;if(e.type==="pointercancel"){go(h.at);loose(false);return}var by=e.clientX-h.x,quick=Math.abs(by)/Math.max(1,performance.now()-h.time)>.4;go(h.at+(Math.abs(by)>t.clientWidth*.2||quick&&Math.abs(by)>20?by<0?1:-1:0));loose(false);t._dragged=performance.now()}
t.addEventListener("pointerup",let_go);t.addEventListener("pointercancel",let_go);
/* The end of a drag is no click on the picture, which would open it large. */
t.addEventListener("click",function(e){if(performance.now()-(t._dragged||-1e4)<80){e.preventDefault();e.stopPropagation()}},true);
var w=0;t.addEventListener("scroll",function(){cancelAnimationFrame(w);w=requestAnimationFrame(function(){if(!t.clientWidth)return;var i=Math.round(t.scrollLeft/t.clientWidth);if(i!==at&&figs[i])show(i)})},{passive:true});show(0)}
window.gxGallery={start:function(){[].slice.call(document.querySelectorAll(".gx-gallery")).forEach(start)}};window.gxGallery.start();
/* Nothing is fetched for a gallery the reader is not near yet. */
var all=[].slice.call(document.querySelectorAll(".gx-gallery"));
if(window.IntersectionObserver){var near,seen=function(e){e.forEach(function(x){if(x.isIntersecting){near.unobserve(x.target);x.target._come()}})};
/* The document named, because in the frame of an online copy the margin counts only then; older browsers don't take it. */
try{near=new IntersectionObserver(seen,{root:document,rootMargin:"300px"})}catch(e){near=new IntersectionObserver(seen,{rootMargin:"300px"})}all.forEach(function(g){near.observe(g)})}else all.forEach(function(g){g._come()});
})();
