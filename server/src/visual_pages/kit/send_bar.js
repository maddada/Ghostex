/* CDXC:SessionChat 2026-12-23 DECISION: User: "For this bar that we show floating at the bottom in live pages, I don't like it. It's covering up part of the screen, and there's margin below it, taking up space ... Actually, it can be on the top, opposite of the side that has those close/minimize buttons." On the page "Live pages: where the send bar goes" the user picked "A. Top, across from the window buttons" for the computer (Q2370) and "A. Flat on the bottom" for the phone (Q2371). Supersedes the 2026-12-16 DECISION ("should be just 1 floating near the bottom one"): there is still just one bar, but it never floats over the page, except for Submit (next).
   CDXC:SessionChat 2026-12-24 DECISION: User, of that row: "please mirror the order of these buttons here on the left when the close button is set to appear on the right side" and "take out the submit button from being shown there and instead have it floating on top of the page on the bottom right so i can click it any time and it's in the right spot"; then, on the page "Live page buttons: what I understood" (Q2616, Q2617): "in the smaller widths it's fine for the submit button to be floating above the content as long as when we reach the end it gets it's own row ... so it doesn't cover the last text/content of the page", the phone's bar stays as it is, and "let's please fully remove the "skip all" action i think it's useless. (for desktop and mobile)". So on a computer Submit is one button that floats over the page (`gx-float`; where, next) and the page ends above it (`data-gx-float`); the row reads outwards from the edge the same way on both sides (`seat`). Supersedes Submit in the top row and its second copy at the page's end.
   CDXC:SessionChat 2026-12-25 DECISION: User, of Submit at the window's bottom right: "yeah, I changed my mind. I want the Submit button to be more centered. I don't like how it's almost touching the bottom-right edge. I want it to be inside the container width that we have for the rest of the content. ... We just need to make sure that we have some height left at the bottom, some padding left at the bottom, specifically for this Send to Agent button to have some space and not cover the last bit of content in the whole page. The button is always shown in the same spot when we scroll to the very bottom. It has its own area to fit into, so it doesn't cover content." So it never moves while the page scrolls, and the page keeps an empty strip at its end as tall as the button and its air (`--gx-float-room`). Supersedes the window's bottom right corner of 2026-12-24.
   CDXC:LivePages 2026-12-27 DECISION: User, with a picture of Ask for changes and Submit: "let's please make these 2 buttons centered middle of the live page instead of aligned right in the container width". So the pair stands in the middle of the page's column (`column`). Supersedes the right edge of the cards of 2026-12-25. Then, of the phone: "on the phone make it right aligned expctpt with landscape or iphone duo landscape for example but when portarit just do right clign": in a phone's bar the pair stands at the right end while the phone is held upright, and in the middle on its side (`sideways`), the count at the left edge in both.
   CDXC:LivePages 2026-12-28 DECISION: User, of the Inbox's Catch up: "maximise the height of the embedded live pages ... they're squished now from top/bottom", then on the page "Catch up: more height for the page" picked "One row for everything" and "Submit joins the row" (Q3482, Q3483). There Ask for changes and Submit stand in Catch up's own row of buttons under the page (`sends` on `__ghostexHostBar`, `barSends`), so nothing floats over the page and it keeps no empty strip at its end. In every other place, and there without room for them or with the page in the whole window, they float in the middle of the page as decided above.
   A page that asks nothing has this same bar with Seen in Submit's place and no count (the LivePages 2026-12-27 DECISION on SEEN_FOOTER in kit.rs).
   Where it is drawn (`data-gx-bar` on <html>): `window`, the page's window draws it in its own row of round buttons (`__ghostexHostBar`, apps/desktop/src/app/window/visual_page_modal/send_bar.js); `top`, a thin row the page draws itself where there is no such row (a browser, the Files view, Catch up, and the page windows of older apps); `bottom`, flat on the bottom edge of a phone.
   The buttons in the page stay the real ones wherever they are drawn: the window shows a copy of the bar's children (`items`) and presses them through `barPress`, so a button added to the bar shows up in every place, the installed apps included. Give it `data-gx-item="<id>"`, and its words through `barText(el, long, short)`.
   What gives way when the row is tight (`data-gx-fold`, one step at a time): nothing at step 1 (the (i)'s until 2026-12-28), Ask for changes into the ⋯ menu (on a phone, after the count's long words; it floats beside Submit elsewhere since 2026-12-26, the DECISION in kit/setup.js), nothing at step 3 (Skip all's until 2026-12-24); the windows of installed apps count both, the count's long words, the main button's long words.
   SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/send_bar.rs (the window's drawing and the same steps), apps/desktop/src/app/native_inbox/run/page_bar.rs (Catch up's). */
function barText(e,long,short){
  if(short==null)short=long;
  if(e.__gxLong===long&&e.__gxShort===short)return;
  e.__gxLong=long;e.__gxShort=short;e.textContent=long;
}
function sendBar(root,bar,send,label,count,status,panels){
  var html=document.documentElement,host=typeof window.__ghostexHostBar==="function"?window.__ghostexHostBar:null;
  /* The host has a place for Ask for changes and Submit as well. */
  var sends=!!(host&&host.sends);
  var phoneApp=!!window.ReactNativeWebView;
  /* A phone app whose own ⋯ menu has Ask for changes says so on <html>, and the page leaves it there; phones that never say keep it in the page. One that says `data-gx-ask-bar` as well wants it left of Submit, and asks `askInBar` whether the page has it. */
  function askInMenu(){return html.hasAttribute("data-gx-ask-menu")&&!html.hasAttribute("data-gx-ask-bar");}
  var fold=0,place="",closed=false,inside=false,told="",LAST=5,view=window.visualViewport,lift=0,zoomKept=false,most=0,was=0,wide=0;
  bar.setAttribute("role","group");bar.setAttribute("aria-label","Send your answers");
  var more=el("button","gx-bar-more");more.type="button";more.setAttribute("aria-label","More");more.setAttribute("aria-haspopup","menu");more.innerHTML='<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>';
  var menu=el("div","gx-bar-menu"),noteCard=el("div","gx-bar-note"),line=el("div","gx-bar-line"),float=el("div","gx-float");
  menu.hidden=noteCard.hidden=float.hidden=true;menu.setAttribute("role","menu");noteCard.setAttribute("role","status");
  bar.insertBefore(more,send);panels.classList.add("gx-bar-panels");panels.append(menu,noteCard);
  document.body.append(float,bar,panels,line);
  function askButton(){return bar.querySelector(".gx-ask-changes")||float.querySelector(".gx-ask-changes");}
  /* On a phone; elsewhere it floats beside Submit and never folds. */
  function foldable(){var ask=bar.querySelector(".gx-ask-changes");return ask&&!askInMenu()?[ask]:[];}
  function away(b){return !b.offsetWidth;}
  /* The ⋯ of a row the page draws itself holds what the row had no room for. The window has its own ⋯ menu. */
  more.addEventListener("click",function(){
    if(!menu.hidden){menu.hidden=true;return;}
    menu.textContent="";
    foldable().filter(away).forEach(function(b){var row=el("button",null,b.textContent+"\u2026");row.type="button";row.disabled=b.disabled;row.setAttribute("role","menuitem");row.addEventListener("click",function(){menu.hidden=true;b.click();});menu.append(row);});
    noteCard.hidden=true;menu.hidden=!menu.children.length;if(!menu.hidden)menu.firstChild.focus();
  });
  document.addEventListener("click",function(e){
    if(!menu.hidden&&!menu.contains(e.target)&&!more.contains(e.target))menu.hidden=true;
    /* The row keeps the short words, with the sentence as their tooltip. */
    if(!noteCard.hidden&&!noteCard.contains(e.target)&&!bar.contains(e.target)&&!float.contains(e.target))noteCard.hidden=true;
  });
  document.addEventListener("keydown",function(e){
    if(e.key!=="Escape")return;
    if(!menu.hidden){e.preventDefault();e.stopPropagation();menu.hidden=true;more.focus();}
    else if(!noteCard.hidden){e.preventDefault();e.stopPropagation();noteCard.hidden=true;}
  },true);
  function note(text,error){noteCard.textContent=text||"";noteCard.classList.toggle("gx-error",!!error);noteCard.hidden=!text;}
  /* What the row says instead of the count: a few words, with the whole sentence under it when there is more to say. */
  function say(long,short,full,error){
    barText(status,long||"",short==null?long||"":short);
    status.classList.toggle("gx-error",!!error);bar.classList.toggle("gx-said",!!long);if(full)status.setAttribute("data-gx-tip",full);else status.removeAttribute("data-gx-tip");note(full,error);
  }
  /* A phone, or an unfolded one, held on its side with room for both ends of the bar. It is how the phone is held that counts, not the shape of the page: with the keyboard up an upright page is wider than tall too. */
  function sideways(){
    var held=screen.orientation&&screen.orientation.type;
    return innerWidth>=480&&(held?held.indexOf("landscape")===0:typeof window.orientation==="number"?window.orientation%180!==0:innerWidth>Math.max(innerHeight,most));
  }
  /* A turn that changes the width puts the buttons in their place at once; one the phone tells of a moment later glides them there. */
  function lean(){
    var on=place==="bottom"&&sideways();if(html.hasAttribute("data-gx-sideways")===on)return;
    var pair=[askButton(),send].filter(function(b){return b&&b.offsetWidth;}),from=pair.map(function(b){return b.getBoundingClientRect().left;}),late=wide===innerWidth&&bar.animate&&!matchMedia("(prefers-reduced-motion:reduce)").matches;
    set("data-gx-sideways",on?"":null);
    if(late)pair.forEach(function(b,i){b.animate({translate:[from[i]-b.getBoundingClientRect().left+"px 0","0 0"]},{duration:180,easing:"ease"});});
  }
  function placeNow(){
    if(host)return"window";
    if(phoneApp||(innerWidth<=820&&window.matchMedia&&matchMedia("(pointer:coarse)").matches))return"bottom";
    return"top";
  }
  function set(name,value){if(value==null)html.removeAttribute(name);else if(html.getAttribute(name)!==value)html.setAttribute(name,value);}
  function shorten(){[count,status].forEach(function(e){if(e.__gxLong==null)return;var t=fold>=4||place==="bottom"&&fold===1?e.__gxShort:e.__gxLong;if(e.textContent!==t)e.textContent=t;});var l=place==="bottom"&&fold>=5?label.__gxShort:label.__gxLong;if(l!=null&&label.textContent!==l)label.textContent=l;}
  function setFold(n){
    fold=n;bar.setAttribute("data-gx-fold",String(n));shorten();
    var hidden=!host&&n>=2&&foldable().length>0;
    bar.classList.toggle("gx-has-more",hidden);
  }
  function fits(){
    var cs=getComputedStyle(bar),room=bar.clientWidth-parseFloat(cs.paddingLeft)-parseFloat(cs.paddingRight),need=0,n=0;
    Array.prototype.forEach.call(bar.children,function(c){var w=c.getBoundingClientRect().width;if(w){need+=w+(place==="bottom"?parseFloat(getComputedStyle(c).marginRight)||0:0);n++;}});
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
      if(e===bar||e===float||e===panels||e===line||bar.contains(e)||panels.contains(e)||/^gx-/.test(e.id)||/(^| )gx-(outside-bar|review-info)/.test(e.className&&e.className.baseVal==null?e.className:""))return;
      var cs=getComputedStyle(e);if(cs.position!=="sticky"&&cs.position!=="fixed")return;
      var at=parseFloat(cs[side]);if(!(at>=0&&at<60))return;
      if(cs.position==="fixed"){if(side==="top"?e.getBoundingClientRect().top>60:e.getBoundingClientRect().bottom<innerHeight-60)return;}
      else for(var p=e.parentElement;p&&p!==document.body;p=p.parentElement){var o=getComputedStyle(p).overflowY;if(o==="auto"||o==="scroll"||o==="hidden")return;}
      e.__gxEdge=[side,e.style.getPropertyValue(side),e.style.getPropertyPriority(side)];e.setAttribute("data-gx-edge","");e.style.setProperty(side,"calc("+at+"px + "+(side==="top"?"var(--gx-bar-over,var(--gx-bar-top,0px))":"var(--gx-bar-bottom,0px)")+")","important");
    });
  }
  /* The bar's children as the window draws them. */
  function items(){
    if(bar.hasAttribute("data-gx-preview-hidden"))return[];
    var said=bar.classList.contains("gx-said"),over=closed&&send.disabled,all=Array.prototype.map.call(bar.children,function(c){
      if(c===more||c.hidden||c===count&&(said||!count.__gxLong)||c===status&&!said||over&&(c===send||c===askButton()))return null;
      var words=c===send?label:c,button=c.tagName==="BUTTON"||c.classList.contains("gx-opens"),long=words.__gxLong!=null?words.__gxLong:c.textContent.trim();
      return{id:c.getAttribute("data-gx-item"),kind:c===send?"primary":button?"button":"text",label:long,short:words.__gxShort!=null?words.__gxShort:long,
        tone:c.classList.contains("gx-error")?"error":c.classList.contains("gx-all")?"good":"",disabled:!!c.disabled,tip:c.getAttribute("data-gx-tip")||"",keys:c.getAttribute("data-gx-tip-keys")||"",
        focused:document.activeElement===c&&c.matches(":focus-visible")};
    }).filter(function(i){return i&&i.id;});
    /* A page without questions has nothing to say here until it is seen. The window takes no items at all for a page without a bar, and would offer Ask for changes in its own menu beside the page's button, so it gets a count without words, which it does not draw. */
    return all.length?all:[{id:"count",kind:"text",label:"",short:""}];
  }
  /* The window's own round buttons come after the bar for the Tab key too: the page has the keyboard, so it holds a button for each, unseen, and the window draws the focus on the real one and presses it. */
  var windowKeys=null;
  if(host&&typeof window.__ghostexHostButton==="function"){
    windowKeys=el("div","gx-window-keys");windowKeys.setAttribute("role","group");windowKeys.setAttribute("aria-label","Window");
    [["more","More"],["pin","Keep open"],["hide","Hide"],["fit","Maximize or center"],["close","Close"]].forEach(function(k){if(k[0]==="fit"&&!window.__ghostexHostButton.fit)return;var b=el("button",null,k[1]);b.type="button";b.setAttribute("data-gx-window",k[0]);b.addEventListener("click",function(){window.__ghostexHostButton(k[0]);});windowKeys.append(b);});
    windowKeys.addEventListener("focusin",function(){tell();});windowKeys.addEventListener("focusout",function(){setTimeout(tell,0);});
  }
  function tell(){if(!host)return;var f=document.activeElement,s=JSON.stringify({items:items(),button:windowKeys&&windowKeys.contains(f)?f.getAttribute("data-gx-window"):""});if(s!==told){told=s;host(s);}}
  /* The middle of the page's column as the reader sees it: of the last card and the ones beside it, whatever width the page gave its cards and whatever it has next to them. Without a card it is the middle of the place they would have. */
  function column(){
    if(float.hidden)return;
    var cards=Array.prototype.filter.call(root.querySelectorAll("gx-question,.gx-notes"),function(c){return c.getClientRects().length;}),last=cards[cards.length-1];
    var spots=(last?cards.filter(function(c){return c.parentNode===last.parentNode;}):[root]).map(function(c){return c.getBoundingClientRect();});
    var from=Math.min.apply(null,spots.map(function(r){return r.left;})),to=Math.max.apply(null,spots.map(function(r){return r.right;})),half=float.offsetWidth/2+16;
    /* A page wider than the window never takes the buttons out of it. */
    var middle=to>from?Math.round(Math.max(half,Math.min(html.clientWidth-half,(from+to)/2+scrollX))*100)/100+"px":"";
    if(html.style.getPropertyValue("--gx-float-middle")!==middle)html.style.setProperty("--gx-float-middle",middle);
    /* A page that keeps <body> as tall as the window, or scrolls in a box of its own, ends below <body>: there the strip goes under the questions. */
    if(html.getAttribute("data-gx-float")===""&&root.getBoundingClientRect().bottom>document.body.getBoundingClientRect().bottom+1)inside=true,set("data-gx-float","inside");
    var tall=float.offsetHeight+"px";if(html.style.getPropertyValue("--gx-float-tall")!==tall)html.style.setProperty("--gx-float-tall",tall);
  }
  if(window.ResizeObserver){var sized=new ResizeObserver(column);[html,document.body,root,float].forEach(function(e){sized.observe(e);});}
  /* Submit floats in the middle of the page's column (`column`) with Ask for changes left of it, or both sit in a phone's bar. The rest of the row is in the order the reader sees it, so the Tab key follows it: the count is always furthest from the window's edge. Nothing is moved that is in its place already, which would take the focus from it. */
  function seat(){
    var low=place==="bottom"||sends,ask=askButton(),order=[count,status,low?ask:null,more].filter(Boolean),held=document.activeElement;
    if(!low&&html.getAttribute("data-gx-controls")==="right")order.reverse();
    if(low)order.push(send);else [ask,send].filter(Boolean).forEach(function(b,i){if(float.children[i]!==b)float.insertBefore(b,float.children[i]||null);});
    if(order.some(function(c,i){return bar.children[i]!==c;}))bar.append.apply(bar,order);
    if(held&&held!==document.activeElement&&(bar.contains(held)||float.contains(held)))held.focus({preventScroll:true});
    /* An answered page has nothing left to press; Send again brings the button back. */
    float.hidden=low||closed&&send.disabled||!ask&&send.hidden||bar.hasAttribute("data-gx-preview-hidden");
    set("data-gx-float",float.hidden?null:inside?"inside":"");column();
  }
  var WATCH={subtree:true,childList:true,characterData:true,attributes:true,attributeFilter:["class","hidden","disabled","data-gx-tip","data-gx-tip-keys","data-gx-preview-hidden"]};
  var watch=new MutationObserver(render);
  function look(){watch.observe(bar,WATCH);watch.observe(float,WATCH);}
  function render(){
    watch.disconnect();
    var p=placeNow(),moved=p!==place;place=p;set("data-gx-bar",p);seat();lean();liftBar();
    if(!host){/* A phone keeps Ask for changes left of Submit while the count's few words leave it room. */
      var from=p==="bottom"?(foldable().length?1:2):0;for(var n=from;n<=LAST;n++){setFold(n);if(fits())break;}
      if(!menu.hidden&&!bar.classList.contains("gx-has-more"))menu.hidden=true;}
    else shorten();
    /* A row with nothing to say yet covers nothing of the page that scrolls under it. */
    set("data-gx-bar-empty",p==="top"&&!bar.classList.contains("gx-said")&&!count.__gxLong?"":null);
    if(p==="bottom")html.style.setProperty("--gx-bar-bottom",bar.offsetHeight+"px");else html.style.removeProperty("--gx-bar-bottom");
    if(moved){paint();clearEdge();}
    tell();
    look();
  }
  function scrolled(){set("data-gx-scrolled",(document.scrollingElement||html).scrollTop>2?"":null);}
  addEventListener("scroll",scrolled,{passive:true});addEventListener("load",function(){clearEdge();render();});
  if(document.fonts&&document.fonts.ready)document.fonts.ready.then(render);
  new MutationObserver(paint).observe(html,{attributes:true,attributeFilter:["data-gx-theme","data-gx-glass","style"]});
  new MutationObserver(render).observe(html,{attributes:true,attributeFilter:["data-gx-ask-menu","data-gx-ask-bar","data-gx-controls"]});
  bar.addEventListener("focusin",tell);bar.addEventListener("focusout",function(){setTimeout(tell,0);});
  /* CDXC:SessionChat 2026-12-24 DECISION: User, of a phone: "When I type in that thing, then it hides the bottom bar for the submit. So I need to click outside that text box in order to get it back so I can click submit. So please fix this." The phone's bar never steps aside for typing: it sits right above the keyboard, and the box being typed in scrolls clear of it. Supersedes hiding it while a box has the focus (#2150).
     A web view that shrinks for its keyboard needs nothing here. One that only shows less of the page (iPhone, a phone's browser) leaves a bar on the bottom edge behind the keyboard, so it is lifted by what the visual viewport lost. The focus is never asked: a press on Submit takes it from the box, and a bar that moved then would lose the press. An iPhone also zooms into a small box and stays zoomed when the keyboard goes, so until it zooms out the bar takes the part of the page that shows; a zoom the reader makes on their own leaves the bar alone. */
  function typing(e){return !!(e&&e.matches&&e.matches("textarea,[contenteditable]:not([contenteditable=false]),input:not([type=checkbox],[type=radio],[type=button],[type=submit],[type=range],[type=color],[type=file])"));}
  /* Where what shows of the page begins, as places in it are measured. With its keyboard up an iPhone measures from there, whatever offsetTop says; a page zoomed in was never seen to. */
  function viewTop(){return!view?0:view.scale>1.01?view.offsetTop:view.pageTop-scrollY;}
  function liftBar(){
    var up=0,room=0,zoomed=false,from=viewTop(),keys=false;
    if(view&&place==="bottom"&&bar.offsetHeight){
      var rest=bar.getBoundingClientRect().bottom+lift;room=Math.round(rest-view.height*view.scale);
      /* Less than any keyboard: rounding. Near its end an iPhone's page goes up by itself, and only the rest is left to make room for. */
      keys=room+view.offsetTop-from>=20;if(!keys||room<0)room=0;
      zoomed=view.scale>1.01&&(keys||zoomKept);if(keys||zoomed)up=Math.max(0,Math.round(rest-from-view.height));
    }
    lift=up;zoomKept=zoomed;set("data-gx-keyboard",keys?"":null);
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
    var gap=html.hasAttribute("data-gx-tight")?3:8,top=viewTop()+gap,floor=bar.getBoundingClientRect().top-gap,r=box.getBoundingClientRect();
    if(r.height>floor-top)r=caretRect(box);if(!r)return;
    var by=r.bottom>floor?r.bottom-floor:r.top<top?r.top-top:0;
    if(Math.abs(by)>1)scrollBy({left:0,top:by,behavior:"instant"});
  }
  /* Only a keyboard or a turned phone moves the page to its box: a browser's own bars come and go while the reader scrolls away from it. */
  function resized(){
    render();var now=view?view.height*view.scale:innerHeight,turned=wide!==innerWidth,less=now<was;
    most=turned?Math.max(now,innerHeight):Math.max(now,most);wide=innerWidth;was=now;
    if(turned||less&&now<most-80)clearOfBar();
  }
  if(view){view.addEventListener("resize",resized);view.addEventListener("scroll",liftBar);}
  addEventListener("resize",resized);
  if(screen.orientation&&screen.orientation.addEventListener)screen.orientation.addEventListener("change",resized);else addEventListener("orientationchange",resized);
  document.addEventListener("focusin",function(){requestAnimationFrame(clearOfBar);});
  document.addEventListener("input",function(){requestAnimationFrame(clearOfBar);});
  window.__ghostexKit.barPress=function(id){var b=Array.prototype.filter.call(bar.children,function(c){return c.getAttribute("data-gx-item")===id;})[0]||(id==="ask"?askButton():null);if(!b||b.disabled)return false;if(window.ghostex&&ghostex.__press)ghostex.__press();b.click();return true;};
  /* The host has room for the two buttons, or no longer: then they float over the page again. */
  window.__ghostexKit.barSends=function(on){on=!!(host&&on);if(on===sends)return;sends=on;render();};
  window.__ghostexKit.askInBar=function(){return !!askButton()&&!askInMenu();};
  /* The window says how much it folded, so Tab skips what it does not show. */
  window.__ghostexKit.barFold=function(n){n=Math.max(0,Math.min(LAST,n|0));if(host&&n!==fold){watch.disconnect();setFold(n);look();}};
  if(windowKeys)document.body.append(windowKeys);
  setFold(0);resized();scrolled();
  return{say:say,close:function(){closed=true;menu.hidden=true;render();},open:function(){closed=false;render();},render:render,main:function(){return send;}};
}
