/* The list of all questions at the right edge of a page (kit/question_list.css).
   CDXC:LivePages 2026-12-26 DECISION: User, on the page "Live pages: section headings have numbers": "please i want on the right side of the live page on desktop especially ability to hover there to see all the questions and which answers so i click to go to one live page please". So a mark for each question stands in the page's empty right edge, and the pointer or the Tab key there opens the list: number of the section, title, the answer so far. A click goes to the question.
   Where the marks have no room (a narrow window, a page whose content reaches the edge) or there is no hover (a phone), the marks are left out. The count in the bar ("2 of 5 answered") is a button that opens the same list, with "Clear" as its last line (`foot`, the 2026-12-30 DECISION in kit/clear_picks.js); until that day it was one only where the marks had no room. One question has no marks: there is nowhere to go.
   All it shows is read from the page as it stands, so a reader of a shared page sees nothing here that the page does not show them, and a question the page keeps hidden is left out.
   CDXC:LivePages 2026-12-30 DECISION: User, with a picture of the marks: "these ones here shouldn't be showing as not answered when i first open if they are answered / also need arrow above and below to jump between qs". So a mark says "open" only once the answers are known (`waiting`, a visitor's own answers that are still being fetched), and an arrow above and one below the marks go to the question before and after. Their tooltip has only the hotkey (`keys`), and the arrows stand still, faded where there is nowhere to go, as the chat's minimap has them (apps/desktop/src/app/native_chat/minimap.rs `minimap_arrow`).
   `host` is what setup.js lends: `place` (kit/steady.js), `count` the bar's count, `panels` what opens from the bar, `suggested(q)` a pick that is only the page's so far, `sent(q)` a card that went on its own, `closed()` a page that takes no answers any more, `waiting()` a page whose answers are not here yet, `went(q)` the reader went to a question, `foot(after)` makes the list's last line. */
function questionList(questions,host){
  var html=document.documentElement,count=host.count,box=el("div"),rail=el("button","gx-ql-rail"),list=el("div","gx-ql-list"),rows=[],now=null,held=null,mode="",isOpen=false,timer=0,due=0,sizing=0,marked=null,markTimer=0;
  /* The marks need this much of the page's own margin, which is 24px at its smallest beside a mouse. */
  var ROOM=22,LOW=320;
  box.id="gx-ql";box.setAttribute("role","navigation");box.setAttribute("aria-label","Questions on this page");
  rail.type="button";rail.setAttribute("aria-label","All questions");list.id="gx-ql-list";
  [rail,count].forEach(function(b){b.setAttribute("aria-controls","gx-ql-list");});
  var up=arrow("up","Previous question",-1),down=arrow("down","Next question",1);
  box.append(up,rail,down);
  document.querySelector(".gx-bar-line").after(box);
  var foot=host.foot?host.foot(function(){close(true);}):null;
  /* Opened from the count, not from the marks. */
  function fromCount(){return list.parentNode===host.panels;}
  function arrow(name,words,by){
    var b=el("button","gx-ql-step gx-ql-"+name);b.type="button";b.setAttribute("aria-label",words);
    b.innerHTML='<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="'+(by<0?"m6 15 6-6 6 6":"m6 9 6 6 6-6")+'"/></svg>';
    b.addEventListener("click",function(){var to=beside(by);if(to)go(to.q,false);});
    /* The open list would cover the arrows. */
    b.addEventListener("pointerenter",function(e){if(e.pointerType!=="touch"&&!e.buttons)close();});
    return b;
  }
  /* The question an arrow goes to. One that is at hand but still below its place, as the first one under a long start of the page, is itself the next one. */
  function beside(by){
    var i=rows.indexOf(now);if(i<0)return null;
    if(by>0&&held!==now.q){var at=aim(seat(now.q));if(at.top-at.s.scrollTop>24&&at.s.scrollHeight-at.s.clientHeight-at.s.scrollTop>2)return now;}
    return rows[i+by]||null;
  }
  function ends(){[[up,-1],[down,1]].forEach(function(a){put(a[0],"aria-disabled",beside(a[1])?"false":"true");});}
  /* The section a question stands in: the last numbered heading above it, unless that heading is in a card or a block of its own beside the question. */
  function numberOf(q){
    var found="";
    Array.prototype.forEach.call(document.querySelectorAll("[data-gx-n]"),function(h){
      if(!(h.compareDocumentPosition(q.el)&Node.DOCUMENT_POSITION_FOLLOWING))return;
      var apart=h.parentElement&&h.parentElement.closest("section,article,aside,li,details,figure,gx-wide,gx-pick,[data-pick],[data-choice],[data-tab],.gx-card,.gx-grid,.gx-options,.gx-frame,.gx-callout,.gx-row");
      if(h.matches("[data-choice],gx-pick,[data-pick]")||apart&&!apart.contains(q.el))return;
      found=h.getAttribute("data-gx-n");
    });
    return found;
  }
  function plain(text){var out="",at=0;refs(text).forEach(function(r){out+=text.slice(at,r.start)+r.label;at=r.end;});return(out+text.slice(at)).replace(/\s+/g," ").trim().slice(0,160);}
  /* The answer on the page in a few words: the picks by the names the page gives them, or the first words that were typed. */
  function answer(q){
    var given={},picks=[];q.collect(given);var v=given[q.key];
    if(v!=null&&v!==SKIPPED){
      if(q.words)return plain(String(v));
      if(typeof v==="object"&&!Array.isArray(v))picks=Object.keys(v).map(function(name){var s=q.el.querySelector('select[name="'+CSS.escape(name)+'"]'),o=s&&s.options[s.selectedIndex];return o&&o.value?o.textContent.trim():"";}).filter(Boolean);
      else picks=(Array.isArray(v)?v:[v]).filter(function(p){return !isOther(p);}).map(function(p){var c=q.choices.filter(function(c){return c.value===p;})[0];return plain(c?c.label:String(p));});
    }
    var note=Object.keys(given).filter(function(k){return k!==q.key;}).map(function(k){return plain(String(given[k]));}).filter(Boolean);
    return picks.length?picks.join(", ")+(note.length?", with a note":""):note[0]||(v===OTHER||Array.isArray(v)&&v.some(isOther)?OTHER:"");
  }
  /* What stands in for a question: its card's line while the card is folded. */
  function seat(q){return q.el.getClientRects().length?q.el:q.el.closest(".gx-one-folded")||q.el;}
  /* Hidden by the page itself, not by a folded card, a closed <details> or a tab, which a click opens. */
  function kept(q){
    if(q.el.getClientRects().length)return getComputedStyle(q.el).visibility!=="hidden";
    for(var n=q.el;n&&n!==html;n=n.parentElement)if(getComputedStyle(n).display==="none"&&!n.matches("gx-tabs>[data-tab]")&&!(n.parentElement&&n.parentElement.closest(".gx-one-folded")))return false;
    return true;
  }
  function rowFor(q){
    var row=el("button","gx-ql-row"),text=el("span","gx-ql-text"),title=el("span","gx-ql-title"),said=el("span","gx-ql-answer"),n=numberOf(q),words=q.el.querySelector(".gx-q-title").textContent.replace(/\s+/g," ").trim();
    row.type="button";if(n)title.append(el("span","gx-ql-n",n+" "));title.append(words||"Question "+(questions.indexOf(q)+1));
    text.append(title,said);row.append(el("span","gx-ql-dot"),text);
    row.addEventListener("click",function(e){go(q,!e.detail);});
    return{q:q,row:row,said:said,mark:el("span","gx-ql-mark")};
  }
  function put(e,name,value){if(e.getAttribute(name)!==value)e.setAttribute(name,value);}
  /* Before the next picture of the page, however often it changed. */
  function sync(){if(due)return;due=1;Promise.resolve().then(function(){if(due)draw();});}
  function draw(){
    due=0;
    var wait=host.waiting(),there=questions.filter(kept);
    if(there.length!==rows.length||rows.some(function(r,i){return r.q!==there[i];})){
      var old=rows,had=document.activeElement;rows=there.map(function(q){return old.filter(function(r){return r.q===q;})[0]||rowFor(q);});
      rail.replaceChildren.apply(rail,rows.map(function(r){return r.mark;}));list.replaceChildren.apply(list,rows.map(function(r){return r.row;}).concat(foot||[]));
      rail.style.setProperty("--gx-ql-count",rows.length);if(list.contains(had))had.focus({preventScroll:true});
      size();
    }
    rows.forEach(function(r){
      var words=answer(r.q),sent=host.sent(r.q),state=wait?"waiting":!words?"open":!sent&&!host.closed()&&host.suggested(r.q)?"suggested":"answered";
      var said=wait?"":!words?host.closed()?"Left blank":"Still open":(sent?"Sent: ":state==="suggested"?"Suggested: ":"")+words;
      put(r.row,"data-state",state);put(r.mark,"data-state",state);if(r.said.textContent!==said)r.said.textContent=said;
    });
    follow();
  }
  /* The question the reader is at: the one they went to or work in until they scroll on, else the first that ends below a line in the upper part of the window. Near the page's start and end that line moves to the window's edge, so the first and the last question get their turn. */
  function follow(){
    if(!rows.length)return;
    pick();ends();
  }
  function pick(){
    var at=held&&rows.filter(function(r){return r.q===held;})[0];
    if(!at){
      var s=host.place.scrollerOf(seat(rows[0].q)),see=host.place.sight(seat(rows[0].q)),tall=see.low-see.top,left=s.scrollHeight-s.clientHeight-s.scrollTop,line=Math.max(Math.min(.4*tall,s.scrollTop),Math.min(tall,tall-left));
      if(s.scrollHeight-s.clientHeight<2)line=0;
      at=rows.filter(function(r){var b=seat(r.q).getBoundingClientRect();return b.height&&b.bottom>=see.top+line;})[0]||rows[rows.length-1];
    }
    if(now===at)return;now=at;
    rows.forEach(function(r){r.mark.classList.toggle("gx-on",r===at);if(r===at)r.row.setAttribute("aria-current","true");else r.row.removeAttribute("aria-current");});
    if(isOpen)reveal(at.row);
  }
  function reveal(row){var top=row.offsetTop-list.clientTop,end=top+row.offsetHeight;if(top-6<list.scrollTop)list.scrollTop=top-6;else if(end+6>list.scrollTop+list.clientHeight)list.scrollTop=end+6-list.clientHeight;}
  function calm(){return !!(window.matchMedia&&matchMedia("(prefers-reduced-motion: reduce)").matches);}
  /* Where the page scrolls to for a question: a little above the middle, or from its top when it is a tall one. */
  function aim(to){var s=host.place.scrollerOf(to),see=host.place.sight(to),r=to.getBoundingClientRect(),free=see.low-see.top-r.height;return{s:s,top:s.scrollTop+r.top-see.top-(free<40?12:free*.35)};}
  function go(q,byKey){
    for(var p=q.el.parentElement;p;p=p.parentElement){
      if(p.tagName==="DETAILS")p.open=true;
      if(p.hidden&&p.matches("gx-tabs>[data-tab]")){var panes=Array.prototype.filter.call(p.parentElement.children,function(c){return c.hasAttribute("data-tab");}),tab=p.parentElement.querySelectorAll(":scope>.gx-seg>button")[panes.indexOf(p)];if(tab)tab.click();}
    }
    var to=seat(q),at=aim(to);
    held=q;follow();host.went(q);
    at.s.scrollTo({top:at.top,left:at.s.scrollLeft,behavior:calm()?"instant":"smooth"});
    clearTimeout(markTimer);if(marked)marked.classList.remove("gx-ql-here");
    marked=to;void to.offsetWidth;to.classList.add("gx-ql-here");markTimer=setTimeout(function(){to.classList.remove("gx-ql-here");marked=null;},2400);
    /* The keyboard goes along; the pointer's list stays open while the pointer is on it, for the next one. */
    if(byKey){if(!to.hasAttribute("tabindex"))to.tabIndex=-1;to.focus({preventScroll:true});}
    if(byKey||fromCount())close();
  }
  function open(focus,counted){
    var home=counted?host.panels:box;clearTimeout(timer);if(list.parentNode!==home){close();home.append(list);}
    if(!isOpen){draw();isOpen=true;list.classList.add("gx-on");(counted?count:rail).setAttribute("aria-expanded","true");if(now)reveal(now.row);}
    if(focus&&now)now.row.focus({preventScroll:true});
  }
  function close(back){
    clearTimeout(timer);if(!isOpen)return;isOpen=false;
    if(back&&list.contains(document.activeElement)){var to=fromCount()?count:rail;quiet=true;to.focus({preventScroll:true});quiet=false;}
    list.classList.remove("gx-on");[rail,count].forEach(function(b){b.setAttribute("aria-expanded","false");});
  }
  var quiet=false;
  rail.addEventListener("pointerenter",function(e){if(mode!=="edge"||e.pointerType==="touch"||e.buttons)return;clearTimeout(timer);timer=setTimeout(function(){open();},isOpen?0:80);});
  box.addEventListener("pointerleave",function(){if(mode!=="edge"||fromCount()){clearTimeout(timer);return;}clearTimeout(timer);timer=setTimeout(function(){if(!list.contains(document.activeElement)||!document.activeElement.matches(":focus-visible"))close();},220);});
  rail.addEventListener("focus",function(){if(!quiet&&rail.matches(":focus-visible"))open();});
  rail.addEventListener("click",function(e){open(!e.detail);});
  box.addEventListener("focusout",function(e){if(mode==="edge"&&!fromCount()&&!box.contains(e.relatedTarget)&&!box.matches(":hover"))close();});
  count.addEventListener("click",function(e){if(!mode)return;if(isOpen&&fromCount())close();else open(!e.detail&&document.activeElement===count,true);});
  count.addEventListener("keydown",function(e){if(mode&&(e.key==="Enter"||e.key===" ")&&!e.repeat){e.preventDefault();e.stopPropagation();count.click();}});
  list.addEventListener("keydown",function(e){
    var step=e.key==="ArrowDown"?1:e.key==="ArrowUp"?-1:0,i=rows.map(function(r){return r.row;}).indexOf(document.activeElement);
    if(e.key==="Home"||e.key==="End")i=e.key==="Home"?0:rows.length-1;else if(!step||i<0)return;else i=Math.max(0,Math.min(rows.length-1,i+step));
    e.preventDefault();e.stopPropagation();rows[i].row.focus({preventScroll:true});reveal(rows[i].row);
  });
  document.addEventListener("keydown",function(e){if(e.key==="Escape"&&isOpen){e.preventDefault();e.stopPropagation();close(true);}},true);
  document.addEventListener("pointerdown",function(e){if(isOpen&&!box.contains(e.target)&&!list.contains(e.target)&&!count.contains(e.target))close();},true);
  /* The reader's own scrolling, or their work in another question, ends the place a click chose. */
  function loose(e){if(held&&!list.contains(e.target)){held=null;ticked();}}
  ["wheel","touchmove"].forEach(function(n){document.addEventListener(n,loose,{capture:true,passive:true});});
  document.addEventListener("keydown",function(e){if(/^(Page|Arrow|Home|End)/.test(e.key))loose(e);},true);
  ["focusin","click"].forEach(function(n){document.addEventListener(n,function(e){var q=questions.filter(function(q){return q.el.contains(e.target);})[0];if(q){held=q;follow();}},true);});
  var ticking=0;
  function ticked(){if(!ticking)ticking=requestAnimationFrame(function(){ticking=0;follow();});}
  document.addEventListener("scroll",ticked,{capture:true,passive:true});
  /* How much of the window's right edge the page leaves empty, down its whole length: words, pictures, controls and cards count, a band's colour right across the page does not. */
  function margin(){
    var wide=html.clientWidth,edge=0,range=document.createRange(),leaf=/^(IMG|SVG|VIDEO|CANVAS|IFRAME|BUTTON|INPUT|SELECT|TEXTAREA|OBJECT|EMBED)$/i,clear=/^(transparent|rgba\(.*, 0\))$/;
    (function walk(node,clip){
      for(var c=node.firstChild;c;c=c.nextSibling){
        if(c.nodeType===3){if(!c.data.trim())continue;range.selectNodeContents(c);edge=Math.max(edge,Math.min(range.getBoundingClientRect().right,clip));continue;}
        if(c.nodeType!==1||/^(SCRIPT|STYLE|TEMPLATE|NOSCRIPT)$/i.test(c.tagName)||node===document.body&&(/^gx-/.test(c.id)||c.matches(".gx-send,.gx-float,.gx-bar-panels,.gx-bar-line,.gx-window-keys,.gx-change-drawer,.gx-outside-bar,.gx-review-info")))continue;
        var look=getComputedStyle(c);if(look.display==="none"||look.visibility==="hidden")continue;
        var r=c.getBoundingClientRect(),whole=leaf.test(c.tagName);
        if(!whole&&!(r.left<=1&&r.right>=wide-1))whole=parseFloat(look.borderRightWidth)>0&&!clear.test(look.borderRightColor)||!clear.test(look.backgroundColor)||look.backgroundImage!=="none";
        if(whole&&r.width)edge=Math.max(edge,Math.min(r.right,clip));
        if(!leaf.test(c.tagName))walk(c,look.overflowX==="visible"?clip:Math.min(clip,r.right));
      }
    })(document.body,Infinity);
    return wide-edge;
  }
  function size(){
    clearTimeout(sizing);
    var free=rows.length>1&&!(window.matchMedia&&matchMedia("(pointer:coarse)").matches)&&html.getAttribute("data-gx-bar")!=="bottom"&&innerHeight>=LOW?margin():0;
    var next=!rows.length||rows.length<2&&!foot?"":free>=ROOM?"edge":"bar";
    if(next==="edge")box.style.setProperty("--gx-ql-right",Math.max(4,Math.min(12,Math.floor((free-16)/2)))+"px");
    if(next===mode)return;
    close();mode=next;box.hidden=mode!=="edge";(mode==="edge"?box:host.panels).append(list);
    /* A class, for the bar redraws on one (kit/send_bar.js); its items() hands a count that opens the list to the app's window as a button. */
    var pressed=!!mode;
    if(pressed){count.setAttribute("role","button");count.tabIndex=0;count.setAttribute("aria-haspopup","true");count.setAttribute("aria-expanded","false");count.setAttribute("data-gx-tip","All questions");}
    else ["role","tabindex","aria-haspopup","aria-expanded","data-gx-tip"].forEach(function(a){count.removeAttribute(a);});
    count.classList.toggle("gx-opens",pressed);
  }
  function resized(){clearTimeout(sizing);sizing=setTimeout(function(){draw();size();},120);}
  box.hidden=true;draw();
  addEventListener("resize",resized);addEventListener("load",resized);if(document.fonts&&document.fonts.ready)document.fonts.ready.then(resized);
  if(window.ResizeObserver)new ResizeObserver(resized).observe(document.body);
  new MutationObserver(resized).observe(html,{attributes:true,attributeFilter:["data-gx-bar"]});
  return{sync:sync,keys:function(before,after){[[up,before],[down,after]].forEach(function(a){if(a[1]){a[0].setAttribute("data-gx-tip","");a[0].setAttribute("data-gx-tip-keys",a[1]);}else{a[0].removeAttribute("data-gx-tip");a[0].removeAttribute("data-gx-tip-keys");}});},at:function(q){held=q;follow();}};
}
