(function(){
/* First in the head of a page that runs inside sharing/online/loader.html, with frame.html in between. The frame has no storage and no server of its own, so what the page keeps and the answers it sends go through the page around it. */
var given=/*gx-kept*/null||{},kept=given.all||{},asked={},count=0,around=window.parent;
function tell(message){message.token=given.token;around.postMessage(message,"*");}
tell({gx:'here'});
function storage(all,session){
  var box={getItem:function(k){k=String(k);return Object.prototype.hasOwnProperty.call(all,k)?all[k]:null;},
    setItem:function(k,v){k=String(k);all[k]=String(v);tell({gx:"keep",session:session,key:k,value:all[k]});},
    removeItem:function(k){k=String(k);delete all[k];tell({gx:"keep",session:session,key:k});},
    clear:function(){Object.keys(all).forEach(box.removeItem);},key:function(n){return Object.keys(all)[n]||null;}};
  Object.defineProperty(box,"length",{get:function(){return Object.keys(all).length;}});
  return box;
}
Object.defineProperty(window,"localStorage",{value:storage(kept,false),configurable:true});
Object.defineProperty(window,"sessionStorage",{value:storage(given.session||{},true),configurable:true});
var fetched=window.fetch;
window.fetch=function(address,options){
  if(address!=="/__gx_share/answers")return fetched.apply(this,arguments);
  return new Promise(function(done){var n=++count;asked[n]=done;tell({gx:"answers",n:n,body:options.body});});
};
addEventListener("message",function(event){
  var m=event.data;if(event.source!==around.parent||!m)return;
  if(m.gx==="reply"&&asked[m.n]){asked[m.n](new Response(m.body,{status:m.status,headers:{"Content-Type":"application/json"}}));delete asked[m.n];}
  if(m.gx==="picture"&&m.bytes)pictures(m.n).forEach(function(i){if(i._url)return;i._url=URL.createObjectURL(new Blob([m.bytes]));i.loading="eager";i.src=i._url;if(i.hasAttribute("data-gx-full"))i.setAttribute("data-gx-full",i._url);});
  /* Not there yet, or no connection: its preview stays, and it is asked for a few times more. */
  if(m.gx==="picture"&&!m.bytes){if((tries[m.n]=(tries[m.n]||0)+1)<4)setTimeout(function(){tell({gx:"picture",n:m.n});},3000*tries[m.n]);else later(m.n);}
  if(m.gx==="arrived"&&window.ghostex)window.ghostex.__arrived(m.why,m.left);
});
/* The pictures beside the page are files of their own: each is asked for when the reader comes near it. A gallery asks for its own (parts/look/gallery.js). */
var wanted={},tries={};
function pictures(n){return [].slice.call(document.querySelectorAll('img[data-gx-online="'+Number(n)+'"]'));}
function want(n){if(n<0||wanted[n]||!pictures(n).length)return;wanted[n]=1;tell({gx:"picture",n:n});}
/* Given up for now: the next swipe to it asks again, and so does the return of the connection. */
var given_up={};
function later(n){wanted[n]=tries[n]=0;given_up[n]=1;pictures(n).forEach(function(i){i._got=0;});}
addEventListener("online",function(){Object.keys(given_up).forEach(function(n){delete given_up[n];want(Number(n));});});
window.gxPicture=function(i){var n=i.getAttribute("data-gx-online");if(n===null)return false;want(Number(n));return true;};
document.addEventListener("DOMContentLoaded",function(){
  var near=new IntersectionObserver(function(seen){seen.forEach(function(s){if(!s.isIntersecting)return;near.unobserve(s.target);var n=Number(s.target.getAttribute("data-gx-online"));want(n);});},{root:document,rootMargin:"800px"}); /* the document named: in a frame of another origin the margin counts only then */
  [].slice.call(document.querySelectorAll("img[data-gx-online]:not([data-gx-full])")).forEach(function(i){near.observe(i);});
});
/* The frame's own address is not the page's, so a link to a part of the page would load the page around it here. */
document.addEventListener("click",function(event){
  var link=event.target&&event.target.closest?event.target.closest('a[href^="#"]'):null;if(!link||event.defaultPrevented)return;
  event.preventDefault();var name=link.getAttribute("href").slice(1),part=null;
  try{part=document.getElementById(decodeURIComponent(name));}catch(e){}
  if(part)part.scrollIntoView({behavior:"smooth"});else if(!name||name==="top")scrollTo({top:0,behavior:"smooth"});
});
})();
