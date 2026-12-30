/* CDXC:LivePages 2026-12-30 DECISION: User, of the scroll bar of a drawing: "make it work just like the one we have for the live page itself, i love that one, but make this one not appear when not scrolling of course". The measures, colours and times are those of the page's own (apps/desktop/src/app/window/visual_page_modal/page_scrollbars.js); change the two together. */
window.gxHair=window.gxHair||(function(){
var STRIP=12,GAP=2,LEAST=32,HOLD=2000;
return function(box){
if(box._thumb)return box._thumb;
var strip=document.createElement("div"),thumb=document.createElement("div"),timer=0,quiet=0,drag=null,length=0,track=0,range=0;
strip.className="gx-hair";strip.hidden=true;strip.setAttribute("aria-hidden","true");strip.append(thumb);
if(getComputedStyle(box.parentNode).position==="static")box.parentNode.style.position="relative";
box.classList.add("gx-haired");box.after(strip);
function place(){
  range=box.scrollWidth-box.clientWidth;track=box.clientWidth-2*GAP;
  strip.hidden=range<=1||getComputedStyle(box).overflowX==="clip";if(strip.hidden)return;
  length=Math.min(track,Math.max(LEAST,Math.round(track*box.clientWidth/box.scrollWidth)));
  strip.style.left=box.offsetLeft+box.clientLeft+"px";strip.style.width=box.clientWidth+"px";strip.style.top=box.offsetTop+box.offsetHeight-STRIP+"px";
  thumb.style.width=length+"px";thumb.style.left=GAP+(track-length)*Math.min(box.scrollLeft,range)/range+"px";
}
function hold(){strip.classList.add("gx-hair-on");clearTimeout(timer);timer=setTimeout(function(){strip.classList.remove("gx-hair-on")},HOLD)}
box.addEventListener("scroll",function(){place();if(performance.now()>quiet)hold()},{passive:true});
strip.addEventListener("pointerenter",function(){strip.classList.add("gx-hair-near")});
strip.addEventListener("pointerleave",function(){if(!drag)strip.classList.remove("gx-hair-near")});
strip.addEventListener("pointerdown",function(e){if(e.button)return;e.preventDefault();strip.setPointerCapture(e.pointerId);
  var r=thumb.getBoundingClientRect(),by=range/Math.max(1,track-length);
  if(e.clientX<r.left||e.clientX>r.right)box.scrollLeft=(e.clientX-strip.getBoundingClientRect().left-GAP-length/2)*by;
  drag={x:e.clientX,at:box.scrollLeft,by:by}});
strip.addEventListener("pointermove",function(e){if(drag)box.scrollLeft=drag.at+(e.clientX-drag.x)*drag.by});
["pointerup","pointercancel"].forEach(function(n){strip.addEventListener(n,function(){if(!drag)return;drag=null;hold();if(!strip.matches(":hover"))strip.classList.remove("gx-hair-near")})});
if(window.ResizeObserver){var o=new ResizeObserver(place);o.observe(box);/* What stands above it in the same frame can grow, such as a longer name. */o.observe(box.parentNode);[].slice.call(box.children).forEach(function(c){o.observe(c)})}
place();
/* `still`: the page itself is about to scroll it, which is no reason to show the bar. */
return box._thumb={place:place,still:function(){quiet=performance.now()+600}}}})();
/* A computer with a touch screen can say it has no mouse, so the first one that moves counts. */
addEventListener("pointermove",function seen(e){if(e.pointerType!=="mouse")return;removeEventListener("pointermove",seen);document.documentElement.classList.add("gx-has-mouse")},{passive:true});
(function(){function all(){[].slice.call(document.querySelectorAll("[data-gx-hair]")).forEach(function(b){window.gxHair(b).place()})}all();addEventListener("load",all)})();
