/* CDXC:SessionChat 2026-12-23 DECISION: User: "For this bar that we show floating at the bottom in live pages, I don't like it. It's covering up part of the screen, and there's margin below it, taking up space ... Actually, it can be on the top, opposite of the side that has those close/minimize buttons." On the page "Live pages: where the send bar goes" the user picked "A. Top, across from the window buttons" for the computer (Q2370) and "A. Flat on the bottom" for the phone (Q2371). Supersedes the 2026-12-16 DECISION ("should be just 1 floating near the bottom one"): there is still just one bar, but it never floats over the page and nothing is kept free at the bottom on a computer.
   Where it is drawn (`data-gx-bar` on <html>): `window`, the page's window draws it in its own row of round buttons (`__ghostexHostBar`, apps/desktop/src/app/window/visual_page_modal/send_bar.js); `top`, a thin row the page draws itself where there is no such row (a browser, the Files view, Catch up, and the page windows of older apps); `bottom`, flat on the bottom edge of a phone.
   The buttons in the page stay the real ones wherever they are drawn: the window shows a copy of the bar's children (`items`) and presses them through `barPress`, so a button added to the bar shows up in every place, the installed apps included. Give it `data-gx-item="<id>"`, and its words through `barText(el, long, short)`.
   What gives way when the row is tight (`data-gx-fold`, one step at a time): the (i), Ask for changes and then Skip all into the ⋯ menu, the count's long words, the main button's long words.
   SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/send_bar.rs (the window's drawing and the same steps). */
function barText(e,long,short){
  if(short==null)short=long;
  if(e.__gxLong===long&&e.__gxShort===short)return;
  e.__gxLong=long;e.__gxShort=short;e.textContent=long;
}
function sendBar(root,bar,send,label,count,status,info,panels){
  var html=document.documentElement,host=typeof window.__ghostexHostBar==="function"?window.__ghostexHostBar:null;
  var phoneApp=!!window.ReactNativeWebView;
  /* A phone app whose own ⋯ menu has Ask for changes says so on <html>, and the page leaves it there; phones that never say keep it in the page. */
  function askInMenu(){return html.hasAttribute("data-gx-ask-menu");}
  var fold=0,place="",closed=false,told="",LAST=5,view=window.visualViewport,lift=0,zoomKept=false;
  bar.setAttribute("role","group");bar.setAttribute("aria-label","Send your answers");
  var more=el("button","gx-bar-more");more.type="button";more.setAttribute("aria-label","More");more.setAttribute("aria-haspopup","menu");more.innerHTML='<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>';
  var menu=el("div","gx-bar-menu"),noteCard=el("div","gx-bar-note"),line=el("div","gx-bar-line"),end=el("div","gx-end"),endButton=el("button","gx-end-button");
  menu.hidden=noteCard.hidden=end.hidden=true;menu.setAttribute("role","menu");noteCard.setAttribute("role","status");endButton.type="button";end.append(endButton);
  bar.insertBefore(more,send);panels.classList.add("gx-bar-panels");panels.append(menu,noteCard);
  root.append(end);document.body.append(bar,panels,line);
  endButton.addEventListener("click",function(){send.click();});
  function foldable(){return ["gx-ask-changes","gx-skip-all"].map(function(c){return bar.querySelector("."+c);}).filter(function(b){return b&&!(askInMenu()&&b.classList.contains("gx-ask-changes"));});}
  function away(b){return !b.offsetWidth;}
  /* The ⋯ of a row the page draws itself holds what the row had no room for. The window has its own ⋯ menu. */
  more.addEventListener("click",function(){
    if(!menu.hidden){menu.hidden=true;return;}
    menu.textContent="";
    foldable().filter(away).forEach(function(b){var row=el("button",null,b.textContent+(b.classList.contains("gx-ask-changes")?"\u2026":""));row.type="button";row.disabled=b.disabled;row.setAttribute("role","menuitem");row.addEventListener("click",function(){menu.hidden=true;b.click();});menu.append(row);});
    noteCard.hidden=true;menu.hidden=!menu.children.length;if(!menu.hidden)menu.firstChild.focus();
  });
  document.addEventListener("click",function(e){
    if(!menu.hidden&&!menu.contains(e.target)&&!more.contains(e.target))menu.hidden=true;
    /* The row keeps the short words, with the sentence as their tooltip. */
    if(!noteCard.hidden&&!noteCard.contains(e.target)&&!bar.contains(e.target)&&!end.contains(e.target))noteCard.hidden=true;
  });
  document.addEventListener("keydown",function(e){
    if(e.key!=="Escape")return;
    if(!menu.hidden){e.preventDefault();e.stopPropagation();menu.hidden=true;more.focus();}
    else if(!noteCard.hidden){e.preventDefault();e.stopPropagation();noteCard.hidden=true;}
  },true);
  function note(text,error,isInfo){noteCard.textContent=text||"";noteCard.__gxInfo=!!isInfo;noteCard.classList.toggle("gx-error",!!error);noteCard.hidden=!text;}
  info.addEventListener("click",function(){if(!noteCard.hidden&&noteCard.__gxInfo){noteCard.hidden=true;return;}hideTip();menu.hidden=true;note(info.getAttribute("aria-label"),false,true);});
  /* What the row says instead of the count: a few words, with the whole sentence under it when there is more to say. */
  function say(long,short,full,error){
    barText(status,long||"",short==null?long||"":short);
    status.classList.toggle("gx-error",!!error);bar.classList.toggle("gx-said",!!long);if(full)status.setAttribute("data-gx-tip",full);else status.removeAttribute("data-gx-tip");note(full,error);
  }
  function placeNow(){
    if(host)return"window";
    if(phoneApp||(innerWidth<=820&&window.matchMedia&&matchMedia("(pointer:coarse)").matches))return"bottom";
    return"top";
  }
  function set(name,value){if(value==null)html.removeAttribute(name);else if(html.getAttribute(name)!==value)html.setAttribute(name,value);}
  function shorten(){[count,status].forEach(function(e){if(e.__gxLong==null)return;var t=fold>=4?e.__gxShort:e.__gxLong;if(e.textContent!==t)e.textContent=t;});var l=fold>=5?label.__gxShort:label.__gxLong;if(l!=null&&label.textContent!==l)label.textContent=l;}
  function setFold(n){
    fold=n;bar.setAttribute("data-gx-fold",String(n));shorten();
    var hidden=!host&&foldable().some(function(b){return n>=(b.classList.contains("gx-ask-changes")?2:3);});
    bar.classList.toggle("gx-has-more",hidden);
  }
  function fits(){
    var cs=getComputedStyle(bar),room=bar.clientWidth-parseFloat(cs.paddingLeft)-parseFloat(cs.paddingRight),need=0,n=0;
    Array.prototype.forEach.call(bar.children,function(c){var w=c.getBoundingClientRect().width;if(w){need+=w;n++;}});
    return need+Math.max(0,n-1)*(parseFloat(cs.columnGap)||0)<=room+.5;
  }
  /* The row a page draws hides what scrolls under it, so it wears the page's own backdrop: a copy of what <html> paints, fixed to the window as the page's is. */
  function paint(){
    if(place==="window")return;
    var a=getComputedStyle(html),b=getComputedStyle(document.body),clear=/^(transparent|rgba\(\d+, \d+, \d+, 0\))$/,body=!clear.test(b.backgroundColor)||b.backgroundImage!=="none",s=bar.style,from=body&&b.backgroundImage!=="none"?b:a;
    s.backgroundColor=body&&!clear.test(b.backgroundColor)?b.backgroundColor:clear.test(a.backgroundColor)?"var(--background)":a.backgroundColor;
    s.backgroundImage=body&&b.backgroundImage==="none"?"none":from.backgroundImage;s.backgroundSize=from.backgroundSize;s.backgroundPosition=from.backgroundPosition;s.backgroundRepeat=from.backgroundRepeat;s.backgroundAttachment="fixed";
  }
  /* A page's own bar stuck to the top or bottom edge moves clear of the row; one that sticks inside a box that scrolls on its own stays. */
  function clearEdge(){
    var side=place==="top"?"top":place==="bottom"?"bottom":"";
    Array.prototype.forEach.call(document.querySelectorAll("[data-gx-edge]"),function(e){var o=e.__gxEdge;if(o){if(o[1])e.style.setProperty(o[0],o[1],o[2]);else e.style.removeProperty(o[0]);}e.removeAttribute("data-gx-edge");});
    if(!side)return;
    Array.prototype.forEach.call(document.body.querySelectorAll("*"),function(e){
      if(e===bar||e===panels||e===line||bar.contains(e)||panels.contains(e)||/^gx-/.test(e.id)||/(^| )gx-(outside-bar|review-info)/.test(e.className&&e.className.baseVal==null?e.className:""))return;
      var cs=getComputedStyle(e);if(cs.position!=="sticky"&&cs.position!=="fixed")return;
      var at=parseFloat(cs[side]);if(!(at>=0&&at<60))return;
      if(cs.position==="fixed"){if(side==="top"?e.getBoundingClientRect().top>60:e.getBoundingClientRect().bottom<innerHeight-60)return;}
      else for(var p=e.parentElement;p&&p!==document.body;p=p.parentElement){var o=getComputedStyle(p).overflowY;if(o==="auto"||o==="scroll"||o==="hidden")return;}
      e.__gxEdge=[side,e.style.getPropertyValue(side),e.style.getPropertyPriority(side)];e.setAttribute("data-gx-edge","");e.style.setProperty(side,"calc("+at+"px + var(--gx-bar-"+side+",0px))","important");
    });
  }
  /* The bar's children as the window draws them. */
  function items(){
    if(bar.hasAttribute("data-gx-preview-hidden"))return[];
    var said=bar.classList.contains("gx-said");
    return Array.prototype.map.call(bar.children,function(c){
      if(c===more||c.hidden||c===count&&(said||!count.__gxLong)||c===status&&!said||c===info&&(said||closed))return null;
      var words=c===send?label:c,button=c.tagName==="BUTTON",long=words.__gxLong!=null?words.__gxLong:words.textContent.trim();
      return{id:c.getAttribute("data-gx-item"),kind:c===info?"info":c===send?"primary":button?"button":"text",label:c===info?c.getAttribute("aria-label"):long,short:words.__gxShort!=null?words.__gxShort:long,
        tone:c.classList.contains("gx-error")?"error":c.classList.contains("gx-all")?"good":"",disabled:!!c.disabled,tip:c.getAttribute("data-gx-tip")||"",keys:c.getAttribute("data-gx-tip-keys")||"",
        focused:document.activeElement===c&&c.matches(":focus-visible")||c.classList.contains("gx-step-on"),away:c===send&&bar.classList.contains("gx-end-on")};
    }).filter(function(i){return i&&i.id;});
  }
  /* The window's own round buttons come after the bar for the Tab key too: the page has the keyboard, so it holds a button for each, unseen, and the window draws the focus on the real one and presses it. */
  var windowKeys=null;
  if(host&&typeof window.__ghostexHostButton==="function"){
    windowKeys=el("div","gx-window-keys");windowKeys.setAttribute("role","group");windowKeys.setAttribute("aria-label","Window");
    [["more","More"],["pin","Keep open"],["hide","Hide"],["close","Close"]].forEach(function(k){var b=el("button",null,k[1]);b.type="button";b.setAttribute("data-gx-window",k[0]);b.addEventListener("click",function(){window.__ghostexHostButton(k[0]);});windowKeys.append(b);});
    windowKeys.addEventListener("focusin",function(){tell();});windowKeys.addEventListener("focusout",function(){setTimeout(tell,0);});
  }
  function tell(){if(!host)return;var f=document.activeElement,s=JSON.stringify({items:items(),button:windowKeys&&windowKeys.contains(f)?f.getAttribute("data-gx-window"):""});if(s!==told){told=s;host(s);}}
  /* At the end of a page that scrolls, the main button is where the reader finished; the row's own keeps its place, empty, while that one shows. Whether the page scrolls is asked without the end button, or it would flip the answer itself. */
  function syncEnd(){
    var se=document.scrollingElement||html,room=end.hidden?0:end.offsetHeight+(parseFloat(getComputedStyle(root).rowGap)||0);
    var show=!closed&&place!=="bottom"&&!bar.hasAttribute("data-gx-preview-hidden")&&se.scrollHeight-room>innerHeight+1;
    if(end.hidden===show)end.hidden=!show;
    if(!show)bar.classList.remove("gx-end-on");
    if(label.__gxLong!=null&&endButton.textContent!==label.__gxLong)endButton.textContent=label.__gxLong;
    endButton.disabled=send.disabled;
    ["data-gx-tip","data-gx-tip-keys"].forEach(function(a){var v=send.getAttribute(a);if(v==null)endButton.removeAttribute(a);else if(endButton.getAttribute(a)!==v)endButton.setAttribute(a,v);});
  }
  var WATCH={subtree:true,childList:true,characterData:true,attributes:true,attributeFilter:["class","hidden","disabled","data-gx-tip","data-gx-tip-keys","data-gx-preview-hidden"]};
  var watch=new MutationObserver(render);
  function render(){
    watch.disconnect();
    var p=placeNow(),moved=p!==place;place=p;set("data-gx-bar",p);liftBar();
    if(!host){var from=p==="bottom"?2:0;for(var n=from;n<=LAST;n++){setFold(n);if(fits())break;}
      if(!menu.hidden&&!bar.classList.contains("gx-has-more"))menu.hidden=true;}
    else shorten();
    if(p==="bottom")html.style.setProperty("--gx-bar-bottom",bar.offsetHeight+"px");else html.style.removeProperty("--gx-bar-bottom");
    if(moved){paint();clearEdge();}
    syncEnd();tell();
    watch.observe(bar,WATCH);
  }
  if(window.IntersectionObserver)new IntersectionObserver(function(all){bar.classList.toggle("gx-end-on",all[all.length-1].isIntersecting&&!end.hidden);},{rootMargin:"0px 0px -10px 0px"}).observe(end);
  function scrolled(){set("data-gx-scrolled",(document.scrollingElement||html).scrollTop>2?"":null);}
  addEventListener("scroll",scrolled,{passive:true});addEventListener("load",function(){clearEdge();render();});
  if(window.ResizeObserver)new ResizeObserver(syncEnd).observe(document.body);
  if(document.fonts&&document.fonts.ready)document.fonts.ready.then(render);
  new MutationObserver(paint).observe(html,{attributes:true,attributeFilter:["data-gx-theme","data-gx-glass","style"]});
  new MutationObserver(render).observe(html,{attributes:true,attributeFilter:["data-gx-ask-menu"]});
  bar.addEventListener("focusin",tell);bar.addEventListener("focusout",function(){setTimeout(tell,0);});
  /* CDXC:SessionChat 2026-12-24 DECISION: User, of a phone: "When I type in that thing, then it hides the bottom bar for the submit. So I need to click outside that text box in order to get it back so I can click submit. So please fix this." The phone's bar never steps aside for typing: it sits right above the keyboard, and the box being typed in scrolls clear of it. Supersedes hiding it while a box has the focus (#2150).
     A web view that shrinks for its keyboard needs nothing here. One that only shows less of the page (iPhone, a phone's browser) leaves a bar on the bottom edge behind the keyboard, so it is lifted by what the visual viewport lost. The focus is never asked: a press on Submit takes it from the box, and a bar that moved then would lose the press. An iPhone also zooms into a small box and stays zoomed when the keyboard goes, so until it zooms out the bar takes the part of the page that shows; a zoom the reader makes on their own leaves the bar alone. */
  function typing(e){return !!(e&&e.matches&&e.matches("textarea,[contenteditable]:not([contenteditable=false]),input:not([type=checkbox],[type=radio],[type=button],[type=submit],[type=range],[type=color],[type=file])"));}
  function liftBar(){
    var up=0,room=0,zoomed=false;
    if(view&&place==="bottom"&&bar.offsetHeight){
      var rest=bar.getBoundingClientRect().bottom+lift;room=Math.round(rest-view.height*view.scale);
      /* Less than any keyboard: rounding. */
      if(room<20)room=0;
      zoomed=view.scale>1.01&&(room>0||zoomKept);if(room||zoomed)up=Math.max(0,Math.round(rest-view.offsetTop-view.height));
    }
    lift=up;zoomKept=zoomed;set("data-gx-keyboard",room?"":null);
    /* A phone on its side: the keyboard leaves a line or two, so the bar gets slim and leaves one to the text. */
    set("data-gx-tight",view&&place==="bottom"&&view.height*view.scale<180?"":null);
    var shows={"--gx-keyboard":up,"--gx-keyboard-room":room,"--gx-view-left":zoomed?view.offsetLeft:0,"--gx-view-right":zoomed?Math.max(0,html.clientWidth-view.offsetLeft-view.width):0};
    for(var name in shows){var v=shows[name]?shows[name]+"px":"";if(html.style.getPropertyValue(name)!==v)html.style.setProperty(name,v);}
  }
  /* Where the caret is in a box too tall to show whole; null when the browser does not say. */
  function caretRect(box){
    if(box.tagName==="TEXTAREA"){
      /* A textarea never says: a copy of it, holding the text up to the caret, is as tall as the caret is low. */
      var cs=getComputedStyle(box),copy=el("div"),at=box.getBoundingClientRect(),low;
      ["font","letterSpacing","lineHeight","padding","borderWidth","borderStyle","textIndent","tabSize","overflowWrap"].forEach(function(p){copy.style[p]=cs[p];});
      copy.style.cssText+=";position:fixed;top:0;left:0;visibility:hidden;box-sizing:border-box;height:auto;white-space:pre-wrap;width:"+(box.clientWidth+parseFloat(cs.borderLeftWidth)+parseFloat(cs.borderRightWidth))+"px";
      copy.textContent=box.value.slice(0,box.selectionEnd)+"\u200b";document.body.append(copy);
      low=Math.min(at.bottom,at.top+copy.offsetHeight-parseFloat(cs.paddingBottom)-box.scrollTop);copy.remove();
      return{top:Math.max(at.top,low-24),bottom:low+4};
    }
    var sel=box.isContentEditable&&getSelection(),r=sel&&sel.rangeCount?sel.getRangeAt(0):null;if(!r||!box.contains(r.endContainer))return null;
    r=r.cloneRange();r.collapse(false);var c=r.getClientRects()[0];if(c&&c.height)return c;
    r.selectNodeContents(box);r.setStart(sel.getRangeAt(0).endContainer,sel.getRangeAt(0).endOffset);
    if(r.toString().replace(/[\u200b\n]/g,""))return null;
    var b=box.getBoundingClientRect();return box.textContent?{top:b.bottom-28,bottom:b.bottom}:{top:b.top,bottom:b.top+28};
  }
  function clearOfBar(){
    var box=document.activeElement;if(place!=="bottom"||!typing(box)||panels.contains(box)||!bar.offsetHeight)return;
    var gap=html.hasAttribute("data-gx-tight")?3:8,top=(view?view.offsetTop:0)+gap,floor=bar.getBoundingClientRect().top-gap,r=box.getBoundingClientRect();
    if(r.height>floor-top)r=caretRect(box);if(!r)return;
    var by=r.bottom>floor?r.bottom-floor:r.top<top?r.top-top:0;
    if(Math.abs(by)>1)scrollBy({left:0,top:by,behavior:"instant"});
  }
  /* Only a keyboard or a turned phone moves the page to its box: a browser's own bars come and go while the reader scrolls away from it. */
  var most=0,was=0,wide=0;
  function resized(){
    render();var now=view?view.height*view.scale:innerHeight,turned=wide!==innerWidth,less=now<was;
    most=turned?Math.max(now,innerHeight):Math.max(now,most);wide=innerWidth;was=now;
    if(turned||less&&now<most-80)clearOfBar();
  }
  if(view){view.addEventListener("resize",resized);view.addEventListener("scroll",liftBar);}
  addEventListener("resize",resized);
  document.addEventListener("focusin",function(){requestAnimationFrame(clearOfBar);});
  document.addEventListener("input",function(){requestAnimationFrame(clearOfBar);});
  window.__ghostexKit.barPress=function(id){var b=Array.prototype.filter.call(bar.children,function(c){return c.getAttribute("data-gx-item")===id;})[0];if(!b||b.disabled)return false;if(window.ghostex&&ghostex.__press)ghostex.__press();b.click();return true;};
  /* The window says how much it folded, so Tab skips what it does not show. */
  window.__ghostexKit.barFold=function(n){n=Math.max(0,Math.min(LAST,n|0));if(host&&n!==fold){watch.disconnect();setFold(n);watch.observe(bar,WATCH);}};
  if(windowKeys)document.body.append(windowKeys);
  setFold(0);resized();scrolled();
  return{say:say,close:function(){closed=true;menu.hidden=true;render();},open:function(){closed=false;render();},render:render,main:function(){return end.hidden?send:endButton;}};
}
