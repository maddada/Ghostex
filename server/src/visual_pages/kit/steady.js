/* CDXC:LivePages 2026-12-24 DECISION: User, of a card sent with "Send this one": "i hate that when i click "send now" it's collapsing the card in the live page instantly and moving my scroll position. it should animate and somehow keep me anchored in the scroll position and it should do it instantly using optimistic updates". So a card folds on the click (kit/send_one.js does not wait for Ghostex), in a short animation, and what the reader sees stays where it was. Supersedes scrolling a folded card back to the top of the window.
   What holds still: the first card edge in sight. A card whose top shows keeps its top and the rest slides up to it; a card that starts above the window shrinks down to its bottom edge, where its button was, and the next card does not move. The same goes for every other change to the page that is made through `keep` (a link added to a sent card, the page being answered, a notice above it).
   WHY measured by hand: a browser's own scroll anchoring is missing in older Safari and web views, never works while a card changes size every frame, and picks its own anchor, so it is off while `keep` works.
   `folds` are the cards that fold (`{node, line, look, rest}`): `look` is "open", "line" or "both" (the line above the open card), and `rest()` runs once the card stands still. A card that keeps its look and only gets taller or shorter slides as well. */
function steadyPage(){
  var html=document.documentElement,folds=[],moving=[],lead=null,raf=0,depth=0,tail=null,free=0;
  function calm(){return document.visibilityState==="hidden"||!window.requestAnimationFrame||!!(window.matchMedia&&matchMedia("(prefers-reduced-motion: reduce)").matches);}
  function page(){return document.scrollingElement||html;}
  /* The box that scrolls the card: the page, or a panel of the agent's own. */
  function scrollerOf(node){
    for(var p=node&&node.parentElement;p&&p!==html;p=p.parentElement){
      if(p.scrollHeight<=p.clientHeight+1||p===document.body&&getComputedStyle(html).overflowY==="visible")continue;
      if(/auto|scroll|overlay/.test(getComputedStyle(p).overflowY))return p;
    }
    return page();
  }
  /* The part of the window the reader sees the page in: under the page's own row at the top, above a phone's bar or the floating Submit at the bottom. */
  function sight(s){
    var where=html.getAttribute("data-gx-bar"),bar=document.querySelector(where==="bottom"?"body>.gx-send":".gx-float"),top=where==="top"?42:0,low=bar&&bar.offsetHeight?bar.getBoundingClientRect().top:innerHeight;
    if(s!==page()){var r=s.getBoundingClientRect();top=Math.max(top,r.top);low=Math.min(low,r.bottom);}
    return{top:top+6,low:low-6};
  }
  function edge(node,side){return{node:node,side:side};}
  function at(e){return e.node.getBoundingClientRect()[e.side];}
  /* Which card edge holds still: the first one in sight in the box that scrolls, else the end of the card that fills the window, else the end of the one above it. */
  function cardEdge(see,s){
    var over=null,above=null,first=null;
    for(var i=0;i<folds.length;i++){
      var f=folds[i],r=f.node.getBoundingClientRect(),down=f.move&&f.move.side==="bottom";
      if(!s.contains(f.node))continue;
      first=first||f;if(!r.height)continue;
      if(!down&&r.top>=see.top&&r.top<=see.low)return edge(f.node,"top");
      if(r.bottom>=see.top&&r.bottom<=see.low)return edge(f.node,"bottom");
      if(r.top<see.top){if(r.bottom>see.low)over=edge(f.node,"bottom");else above=edge(f.node,"bottom");}
    }
    return over||above||edge((first||folds[0]).node,"top");
  }
  /* For a change that can be anywhere on the page: what is in sight from the top down, and the first of it that is still there afterwards holds still. */
  function inSight(s,see){
    var out=[],box=(s===page()?html:s).getBoundingClientRect();
    for(var y=see.top+2;y<see.low;y+=22)[.5,.25].forEach(function(x){
      var e=document.elementFromPoint(box.left+box.width*x,y);if(!e||!s.contains(e)||out.some(function(o){return o.node===e;}))return;
      var r=e.getBoundingClientRect();if(r.top<see.top&&r.height>160)return;
      for(var p=e;p&&p!==html;p=p.parentElement)if(/fixed|sticky/.test(getComputedStyle(p).position))return;
      out.push(edge(e,r.top>=see.top?"top":"bottom"));
    });
    return out;
  }
  /* A page that got shorter would pull the reader up. One pixel far down keeps its length, without touching the layout, until they scroll away from the end. */
  function reach(end){
    if(!tail){tail=el("div");tail.id="gx-tail";tail.setAttribute("aria-hidden","true");tail.style.cssText="position:absolute;left:0;top:0;width:1px;height:1px;visibility:hidden;pointer-events:none";}
    if(!tail.isConnected)html.append(tail);
    /* From where it is now: a page that is short even for a moment pulls the reader up at once. */
    tail.__gxEnd=end;tail.style.top=(parseFloat(tail.style.top)||0)+end-1-(tail.getBoundingClientRect().top+page().scrollTop)+"px";
  }
  function trim(){
    if(!tail||!tail.isConnected||depth||moving.length)return;
    var s=page(),end=s.scrollTop+innerHeight,b=document.body,length=b.getBoundingClientRect().bottom+(parseFloat(getComputedStyle(b).marginBottom)||0)+s.scrollTop;
    if(end<=length)tail.remove();else if(end<tail.__gxEnd-.5)reach(end);
  }
  addEventListener("scroll",trim,{passive:true});addEventListener("resize",trim);
  /* By whole pixels: some browsers cut a fraction off, always the same way. */
  function scrollBy(s,by){
    by=Math.round(by);if(!by)return;
    var y=s.scrollTop+by;if(s===page()&&y+innerHeight>s.scrollHeight)reach(y+innerHeight);
    s.scrollTo({left:s.scrollLeft,top:y,behavior:"instant"});
  }
  /* The browser's own anchoring is off (send_one.css) until the frame after the last correction. */
  function own(on){cancelAnimationFrame(free);if(on)html.classList.add("gx-steady");else free=requestAnimationFrame(function(){free=requestAnimationFrame(function(){html.classList.remove("gx-steady");});});}
  /* A move is one frame old when it starts, so the frame that follows the click already shows it. */
  var FRAME=16;
  /* Starts without a jerk and lands softly. */
  function ease(t){return t>=1?1:1-Math.pow(1-t,3)*(1+3*t);}
  function size(m,height){
    /* In whole pixels from where it started: a page scrolls by whole pixels, so anything else would make the text beside it tremble. */
    var n=m.fold.node;height=m.from-Math.round(m.from-height);n.style.setProperty("height",height+"px","important");
    /* A card that shrinks to its bottom edge shows its end all the way, so its text stands still. */
    if(m.side==="bottom")n.scrollTop=m.full-height;
  }
  var DRESS={"box-sizing":"border-box","min-height":"0","max-height":"none","overflow":"hidden","overflow-anchor":"none"};
  function dress(m,height){
    var f=m.fold,n=f.node,loose=getComputedStyle(n).position==="static",left=n.clientLeft,top=n.clientTop;m.own=[];
    Object.keys(DRESS).concat("height","position").forEach(function(p){m.own.push([p,n.style.getPropertyValue(p),n.style.getPropertyPriority(p)]);});
    Object.keys(DRESS).forEach(function(p){n.style.setProperty(p,DRESS[p],"important");});
    if(loose)n.style.setProperty("position","relative");
    if(!m.plain)n.classList.add("gx-one-moving");if(m.cross)n.classList.add("gx-one-cross");
    if(m.cross&&f.line){f.line.style.left=m.line.left-left+"px";f.line.style.width=m.line.width+"px";f.line.style.top=m.line.top-top+(m.side==="bottom"?m.full-m.low:0)+"px";}
    size(m,height);
  }
  function undress(m){
    var f=m.fold,n=f.node;if(m.side==="bottom")n.scrollTop=0;
    m.own.forEach(function(p){if(p[1])n.style.setProperty(p[0],p[1],p[2]);else n.style.removeProperty(p[0]);});
    n.classList.remove("gx-one-moving","gx-one-cross");if(f.line)f.line.style.left=f.line.style.width=f.line.style.top="";
  }
  function still(m){m.fades.forEach(function(a){a.cancel();});m.fades=[];}
  /* The card's own content and its line change over while the card moves. */
  function fade(m,seen,now){
    var f=m.fold,line=f.line,closing=m.closing;m.fades=[];if(m.plain)return;
    function play(node,frames){if(!node.animate)return;var a=node.animate(frames,{duration:Math.max(1,m.t0+m.ms-now),fill:"both"});if(m.t0===now-FRAME)a.currentTime=FRAME;m.fades.push(a);}
    Array.prototype.forEach.call(f.node.children,function(c){
      if(c===line)return;
      var full=getComputedStyle(c).opacity,from=seen.get(c);
      play(c,closing?[{opacity:from||full,offset:0},{opacity:0,offset:.5},{opacity:0,offset:1}]:[{opacity:from||0,offset:0},{opacity:from||0,offset:.15},{opacity:full,offset:.8},{opacity:full,offset:1}]);
    });
    if(!line)return;
    if(m.cross){var was=seen.get(line);play(line,closing?[{opacity:was||0,offset:0},{opacity:was||0,offset:.2},{opacity:1,offset:.7},{opacity:1,offset:1}]:[{opacity:was||1,offset:0},{opacity:0,offset:.35},{opacity:0,offset:1}]);}
    else if(m.shift)play(line,closing?[{transform:"none"},{transform:"translate("+-m.shift[0]+"px,"+-m.shift[1]+"px)"}]:[{transform:"translate("+-m.shift[0]+"px,"+-m.shift[1]+"px)"},{transform:"none"}]);
  }
  function rest(f){if(f.rest)f.rest();}
  function stop(m){still(m);undress(m);m.fold.move=null;moving.splice(moving.indexOf(m),1);rest(m.fold);}
  function step(){
    raf=0;if(!lead)return;
    var now=performance.now(),there=!!lead.node.getClientRects().length,was=at(lead)-lead.off;depth++;
    moving.slice().forEach(function(m){var t=(now-m.t0)/m.ms;if(t>=1)stop(m);else size(m,m.from+(m.to-m.from)*ease(t));});
    var part=ease((now-lead.t0)/lead.ms),want=was+(part-lead.part)*lead.far;lead.part=part;
    /* Only what this frame changed is taken back, so the reader can scroll meanwhile; `off` is the part of a pixel the browser would not scroll. */
    if(there&&lead.node.getClientRects().length){scrollBy(lead.s,at(lead)-want);lead.off=at(lead)-want;if(Math.abs(lead.off)>1.5)lead.off=0;}
    depth--;
    if(moving.length||part<1)raf=requestAnimationFrame(step);else{lead=null;own(false);trim();}
  }
  document.addEventListener("visibilitychange",function(){if(document.visibilityState==="hidden"&&lead){moving.forEach(function(m){m.ms=0;m.t0=-1;});lead.ms=1;lead.t0=-1;cancelAnimationFrame(raf);step();}});
  function box(f){
    var r=f.node.getBoundingClientRect(),l=f.line&&f.line.getClientRects().length?f.line.getBoundingClientRect():null;
    return{look:f.look,move:f.move||null,top:r.top,bottom:r.bottom,height:r.height,line:l&&{left:l.left-r.left,top:l.top-r.top,width:l.width,height:l.height}};
  }
  /* Runs `work`, which changes the page in one go, and holds the reader's place. `opt`: `at` the edge that holds still (`edge`), `to` where it should end instead, `show` a card whose line has to end in sight, `anywhere` for a change that is not about the cards, `still` for no animation. Returns where the edge was and where the page is scrolled to, for a way back. */
  function keep(work,opt){
    if(depth){work();return null;}
    opt=opt||{};
    var about=opt.at||opt.show||(opt.anywhere?null:folds[0]);
    /* Ghostex's answer comes while the pressed card still moves: its panel goes on being the one that holds. */
    var s=lead&&!opt.at&&!opt.show&&!opt.anywhere?lead.s:scrollerOf(about&&about.node),see=sight(s);
    /* A reader at the very top sees what is added there. */
    if((opt.anywhere||!folds.length)&&!opt.at&&s.scrollTop<1&&!moving.length){work();folds.forEach(rest);return null;}
    /* While cards move, what holds still already goes on holding still, also when it only just comes out from behind the floating Submit. */
    function visible(y){return y>=see.top-1&&y<=see.low+1;}
    var on=lead&&!opt.at&&lead.s===s&&lead.node.getClientRects().length&&(visible(at(lead))||visible(at(lead)+(1-lead.part)*lead.far))?lead:null;
    var list=opt.at?[opt.at]:on?[on]:opt.anywhere||!folds.length?inSight(s,see):[cardEdge(see,s)],from=list.map(at),was=folds.map(box),seen=new Map();
    if(!list.length){work();folds.forEach(rest);return null;}
    own(true);if(s===page())reach(s.scrollTop+innerHeight);
    moving.forEach(function(m){Array.prototype.forEach.call(m.fold.node.children,function(c){seen.set(c,getComputedStyle(c).opacity);});still(m);undress(m);});
    depth++;try{work();}finally{depth--;}
    /* From here to the end the page is as it will be; then each moving card is put back to the height it has now. */
    var i=0;while(i<list.length-1&&!list[i].node.getClientRects().length)i++;
    var e=list[i],p0=from[i],p1=at(e),to=opt.to!=null?opt.to:on?p0+(1-on.part)*on.far:p0;
    var pressed=opt.show&&was[folds.indexOf(opt.show)];
    if(pressed&&pressed.bottom>see.top&&pressed.top<see.low){var line=opt.show.node.getBoundingClientRect(),lands=line.top+to-p1;if(lands+line.height>see.low)lands=see.low-line.height;lands=Math.max(see.top,lands);to=lands-line.top+p1;}
    var y=Math.max(0,s.scrollTop+p1-to);if(s!==page())y=Math.min(y,s.scrollHeight-s.clientHeight);
    to=p1-(y-s.scrollTop);
    var quiet=opt.still||calm(),now=performance.now(),longest=0,top=see.top-40,low=see.low+40;
    moving=[];
    folds.map(function(f,n){return{f:f,a:was[n],b:box(f)};}).forEach(function(c){
      var f=c.f,a=c.a,b=c.b,old=a.move,m=null;f.move=null;
      if(quiet)return;
      if(a.look===b.look&&old){m=old;m.to=m.closing?b.height:Math.min(m.to,b.height);}
      /* A card that only follows the one beside it in its row slides with that one. */
      else if(a.look===b.look&&!opt.anywhere&&!(a.look==="line"&&a.line&&b.line&&Math.abs(a.line.height-b.line.height)>3))return;
      else if(Math.abs(b.height-a.height)>3&&b.height&&a.height&&a.bottom>top&&a.top<low){
        var plain=a.look===b.look,closing=plain?b.height<a.height:b.look==="line",cross=!plain&&(a.look==="open"||b.look==="open"),side=plain?"top":opt.at&&opt.at.node===f.node?opt.at.side:a.top<see.top?"bottom":"top";
        m={fold:f,plain:plain,closing:closing,cross:cross,side:side,full:closing?old?old.full:a.height:b.height,low:closing?b.height:old?old.low:a.height,line:(closing?b.line:old?old.line:a.line)||{left:0,top:0,width:0},from:a.height,to:b.height,t0:now-FRAME};
        if(!plain&&!cross&&a.line&&b.line){var o=closing?a.line:b.line,l=closing?b.line:a.line;m.shift=[o.left-l.left,o.top-l.top];}
        /* What is out of sight anyway folds at once, so a card of three windows does not rush by. */
        var room=side==="bottom"?a.bottom-top:low-a.top;
        if(closing)m.from=Math.max(m.to,Math.min(m.from,room));else m.to=Math.max(m.from,Math.min(m.to,room));
        m.ms=Math.min(340,180+Math.abs(m.to-m.from)*.2);
      }
      if(m){f.move=m;moving.push(m);}
    });
    moving.forEach(function(m){
      longest=Math.max(longest,m.t0+m.ms-now);
      dress(m,m.from+(m.to-m.from)*(m.t0===now-FRAME?0:ease((now-m.t0)/m.ms)));fade(m,seen,now);
    });
    /* What moves starts from where it was; without a moving card the page is simply put right. */
    if(moving.length){
      scrollBy(s,at(e)-p0);
      lead={node:e.node,side:e.side,s:s,far:to-p0,part:0,t0:now-FRAME,ms:longest+FRAME,off:at(e)-p0};if(Math.abs(lead.off)>1.5)lead.off=0;
    }else{scrollBy(s,at(e)-to);lead=null;own(false);}
    folds.forEach(function(f){if(!f.move)rest(f);});
    if(moving.length){if(!raf)raf=requestAnimationFrame(step);}else trim();
    return{edge:e,from:p0,to:to,scroll:y,s:s};
  }
  return{keep:keep,edge:edge,add:function(f){folds.push(f);},scrollerOf:scrollerOf,sight:function(node){return sight(scrollerOf(node));}};
}
