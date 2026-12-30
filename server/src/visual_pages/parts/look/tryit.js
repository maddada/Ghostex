(function(){
/* One state per Try it (or per canvas that stands alone); every drawing of it hears each change, so a press on the phone also shows on the computer. */
function el(t,c,x){var e=document.createElement(t);if(c)e.className=c;if(x)e.textContent=x;if(t==="button")e.type="button";return e}
function root(c){return c.closest(".gx-try")||c}
function tell(r){(r.matches(".gx-canvas")?[r]:[].slice.call(r.querySelectorAll(".gx-canvas"))).forEach(function(c){var w=c.querySelector("iframe").contentWindow;w&&w.postMessage({gxState:r._s||{}},"*")});if(r._draw)r._draw()}
function go(r,t){r._s=r._s||{};String(t).split(";").forEach(function(p){var i=p.indexOf("=");if(i>0)r._s[p.slice(0,i).trim()]=p.slice(i+1).trim()});tell(r)}
/* The drawing gets the page's own look, so it is the same card as on the page. */
function fill(r){var s=r.querySelector(':scope>script[type="application/json"]');if(!s)return;var d=JSON.parse(s.textContent),look=["ghostex-theme","ghostex-kit","ghostex-fit"].map(function(i){var e=document.getElementById(i);return e?"<style>"+e.textContent+"</style>":""}).join(""),
page='<!doctype html><html'+(d.own?"":" data-gx-page")+' data-gx-theme="'+(document.documentElement.getAttribute("data-gx-theme")||"dark")+'"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width">'+(d.own?d.inside:look+d.inside+"<style>"+d.css+"html,body{min-height:0!important;background:none!important}html::before,html::after,body::before,body::after{display:none!important}body{padding:0!important}gx-questions{--gx-gutter:0px;--gx-text-width:4000px;min-height:0!important;max-width:none!important;margin:0!important;padding:1px!important}gx-questions>:first-child{margin-top:0!important}.gx-card{margin:0!important}</style>")+"</head><body>"+(d.own?d.html:"<gx-questions>"+d.html+"</gx-questions>")+"</body></html>";
[].slice.call(r.querySelectorAll(".gx-canvas iframe")).forEach(function(f){f.srcdoc=page})}
function start(r){if(r._s)return;fill(r);var sw=JSON.parse(r.dataset.switches||"[]"),bar=el("div","gx-try-bar"),segs=[];function fresh(){r._s={};sw.forEach(function(x){r._s[x.name]=x.values[0]})}fresh();
sw.forEach(function(x){var d=el("div"),g=el("div","gx-seg");g.setAttribute("role","group");g.setAttribute("aria-label",x.name);d.append(el("span","",x.name),g);x.values.forEach(function(v){var b=el("button","",v);b.onclick=function(){(x.clears||[]).forEach(function(k){delete r._s[k]});r._s[x.name]=v;tell(r)};b._is=function(){return r._s[x.name]===v};segs.push(b);g.append(b)});bar.append(d)});
var again=el("button","gx-button gx-try-again","Start again");again.onclick=function(){fresh();tell(r)};bar.append(again);r.prepend(bar);
r._draw=function(){segs.forEach(function(b){b.setAttribute("aria-pressed",b._is())});again.hidden=!Object.keys(r._s).some(function(k){return r._s[k]&&!sw.some(function(x){return x.name===k})})};tell(r)}
function all(){return [].slice.call(document.querySelectorAll(".gx-canvas"))}
addEventListener("message",function(e){var d=e.data;if(!d||typeof d!=="object"||!("gxGo" in d||d.gxHello))return;all().forEach(function(c){if(c.querySelector("iframe").contentWindow!==e.source)return;if("gxGo" in d)go(root(c),d.gxGo);else tell(root(c))})});
window.gxTry={start:function(){[].slice.call(document.querySelectorAll(".gx-try")).forEach(start)}};window.gxTry.start();
})();
