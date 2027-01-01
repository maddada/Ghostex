//! The scripts that inspect the page from inside.

/// Waits for the page to load and settle, then reads the kit's fit report and the page's size.
/// `page` is false while Chrome still shows the blank tab it started with.
pub(super) const PROBE: &str = r#"(function(){
if(location.hostname!=="page.localhost")return Promise.resolve({page:false});
return new Promise(function(done){
  function settle(){setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){
    var d=document.documentElement,fit=window.__ghostexFit||null,kit=window.__ghostexKit||null;
    done({page:true,fit:fit?JSON.parse(JSON.stringify(fit)):null,kit:kit?JSON.parse(JSON.stringify(kit)):null,docWidth:d.scrollWidth,viewport:d.clientWidth,height:Math.max(d.scrollHeight,document.body?document.body.scrollHeight:0)});
  });});},300);}
  if(document.readyState==="complete")settle();else addEventListener("load",settle,{once:true});
});
})()"#;

/// Run once the page has loaded (`PROBE`), as `(INSPECT)(textScale)`: draws the text larger when
/// asked (every element's font size and pixel line height times the scale, the way Android's font
/// size setting does, then a `load` event so the kit fits the page again), waits for the page to
/// settle, then answers the kit's reports, the page's size and `problems`, what the page itself
/// gets wrong:
///
/// - `spill`: a box whose own child or text reaches past its edge (the deepest box: a box whose
///   overflow comes only from a grandchild is left to the child that holds it);
/// - `clipped`: the same in a box that hides its overflow without an ellipsis, so content is cut;
/// - `unreachable`: content placed left of where a sideways scroller starts, which no scrolling
///   reaches (a centred row in an `overflow-x:auto` box);
/// - `overlap`: text drawn over other text (ignoring text cleanly covered by a solid, opaque
///   floating layer painted above it such as an open dropdown or dialog, while still catching
///   same-layer text, translucent overlays, viewport-fixed boxes, text spilling out of a menu, and
///   normal-flow boxes that slide over text); the answered pill floats over the page on purpose, so
///   it counts only when it covers text or a control with the page scrolled to its end, where the
///   kit gives it room;
/// - `overlapHints`: solid in-flow boxes with explicit elevation (`z-index > 0` and shadow) that
///   cover text without spilling out of their container (reported as a non-blocking hint);
/// - `offcentre`: a block of a `<gx-wide>` band, or an option card in it, whose mockups fill only
///   one side of it, as when a second column wrapped under the first;
/// - `adrift`: words or controls (a tab bar, a caption) that start at the far left of a block wider
///   than the page's text, left of both the text and the mockups they belong to;
/// - `ink`: how many of the page's characters show (`blank_finding`).
///
/// Each of the others names the element by a CSS selector unique in the page.
///
/// CDXC:SessionChat 2026-12-27 WHY:
/// Comparing only text bounding rectangles refused solid open dropdowns and popovers in mockups at
/// 130% text, forcing pages to hide covered rows by hand (S790). When two text rects intersect, the
/// check now queries `document.elementsFromPoint` across the intersection (scrolling into view and
/// briefly lifting `pointer-events:none` only when needed) and verifies CSS stacking order,
/// effective opacity, blend mode and solid background. Per CSS 2.1 Appendix E, a `position:static`
/// non-stacking-context block paints its background in Step 4 behind Step 7 inline text, so only
/// positioned or stacking-context layers count as painting over sibling text. Out-of-flow solid
/// layers (`position:absolute`, top-layer `<dialog open>` / `:popover-open`, or `fixed` inside a
/// transformed container) pass cleanly; normal-flow boxes that cover text (including solid cards
/// spilling vertically over the next paragraph via padding) remain refusals unless explicit
/// `z-index > 0` plus shadow with no container spill makes intent ambiguous, which emits a hint.
pub(super) const INSPECT: &str = r###"function(scale){
return new Promise(function(done){
var LIMIT=8000,SHOWN=12,SKIP=/^(SCRIPT|STYLE|TEMPLATE|NOSCRIPT|BR|WBR|HEAD|META|LINK|TITLE|OPTION|TEXTAREA|INPUT|SELECT)$/;
var KIT_CHROME=".gx-tally,.gx-rowbar,.gx-send,.gx-float,.gx-bar-panels,.gx-theme-switch,#gx-tip,#gx-peek";
function svgPart(e){return typeof SVGElement!=="undefined"&&e instanceof SVGElement&&!(e instanceof SVGSVGElement);}
if(Math.abs(scale-1)>0.001&&document.body){
  var sized=[];
  [document.documentElement,document.body].concat(Array.prototype.slice.call(document.body.querySelectorAll("*"))).forEach(function(e){
    if(svgPart(e)||SKIP.test(e.tagName)&&e.tagName!=="TEXTAREA"&&e.tagName!=="INPUT"&&e.tagName!=="SELECT")return;
    var cs=getComputedStyle(e);sized.push([e,parseFloat(cs.fontSize),cs.lineHeight]);
  });
  sized.forEach(function(v){
    if(v[1])v[0].style.setProperty("font-size",(v[1]*scale)+"px","important");
    if(/px$/.test(v[2]))v[0].style.setProperty("line-height",(parseFloat(v[2])*scale)+"px","important");
  });
  dispatchEvent(new Event("load"));
}
setTimeout(function(){requestAnimationFrame(function(){requestAnimationFrame(function(){
  var d=document.documentElement,fit=window.__ghostexFit||null,kit=window.__ghostexKit||null;
  done({page:true,fit:fit?JSON.parse(JSON.stringify(fit)):null,kit:kit?JSON.parse(JSON.stringify(kit)):null,docWidth:d.scrollWidth,viewport:d.clientWidth,height:Math.max(d.scrollHeight,document.body?document.body.scrollHeight:0),problems:problems()});
});});},400);
function visible(e){return e.checkVisibility?e.checkVisibility({opacityProperty:true,visibilityProperty:true}):true;}
function classes(e){var c=e.getAttribute&&e.getAttribute("class");return c?c.trim().split(/\s+/).filter(function(x){return x&&!/^gx-(fit|more|has-)/.test(x);}):[];}
function esc(t){return window.CSS&&CSS.escape?CSS.escape(t):t;}
function part(e){
  var s=e.tagName.toLowerCase();if(e.id)return s+"#"+esc(e.id);
  var c=classes(e).slice(0,2);if(c.length)s+="."+c.map(esc).join(".");
  ["data-choice","data-tab","tag"].forEach(function(a){var v=e.getAttribute(a);if(v!==null&&v.length<40)s+="["+a+"=\""+v.replace(/["\\]/g,"\\$&")+"\"]";});
  return s;
}
function selector(e){
  var parts=[],n=e;
  while(n&&n.nodeType===1&&n!==document.documentElement&&n!==document.body){
    var p=part(n),parent=n.parentElement;
    if(parent){var twins=0;for(var c=parent.firstElementChild;c;c=c.nextElementSibling){try{if(c.matches(p))twins++;}catch(_){twins=2;}}if(twins>1)p+=":nth-child("+(Array.prototype.indexOf.call(parent.children,n)+1)+")";}
    parts.unshift(p);
    if(n.id)break;
    try{if(document.querySelectorAll(parts.join(" > ")).length===1&&parts.length>1)break;}catch(_){}
    n=parent;
  }
  return parts.join(" > ");
}
function said(e){var t=(e.textContent||"").replace(/\s+/g," ").trim();return t.length>40?t.slice(0,39)+"…":t;}
function textSaid(t){var s=t.data.replace(/\s+/g," ").trim();return s.length>40?s.slice(0,39)+"…":s;}
function textRects(t){var r=document.createRange();r.selectNodeContents(t);return Array.prototype.filter.call(r.getClientRects(),function(x){return x.width>=1&&x.height>=1;});}
/* The child (or text) of e reaching furthest past e's inside edges. */
function worst(e,left,right,leftOnly){
  var best=null,most=1;
  for(var n=e.firstChild;n;n=n.nextSibling){
    var rects,what;
    if(n.nodeType===1){
      if(SKIP.test(n.tagName)||svgPart(n))continue;
      var cs=getComputedStyle(n);if(cs.position==="absolute"||cs.position==="fixed"||cs.display==="none")continue;
      var r=n.getBoundingClientRect();if(!r.width||!r.height)continue;rects=[r];what=n;
    }else if(n.nodeType===3&&n.data.trim()){rects=textRects(n);what=n;}else continue;
    rects.forEach(function(r){
      var past=Math.max(leftOnly?0:r.right-right,left-r.left);
      if(past>most){most=past;best=what;}
    });
  }
  return best&&{node:best,past:Math.round(most)};
}
function name(node){if(node.nodeType!==3)return selector(node);var t=textSaid(node);return /"/.test(t)?"its text "+t:"its text \""+t+"\"";}
function colorAlpha(c){
  if(!c||c==="none"||c==="transparent")return 0;
  var b=rgba(c);if(b)return b.a;
  var m=/\/\s*([\d.]+)(%?)\s*\)$/.exec(c.trim());
  if(m){var a=parseFloat(m[1]);return isNaN(a)?0:(m[2]?a/100:a);}
  return /^[a-z-]+\([^)]+\)$/i.test(c.trim())?1:0;
}
function gradientAlpha(img){
  if(!img||img==="none"||!/^(repeating-)?(linear|radial|conic)-gradient\(/i.test(img.trim()))return 0;
  if(/\btransparent\b/i.test(img))return 0;
  var colors=img.match(/rgba?\([^)]+\)|(?:oklch|oklab|lab|lch|hwb|color)\([^)]+\)/gi);
  if(!colors||!colors.length)return 0;
  for(var i=0;i<colors.length;i++)if(colorAlpha(colors[i])<0.95)return 0;
  return 1;
}
function bgAlpha(cs){
  if(cs.backgroundClip==="text"||cs.webkitBackgroundClip==="text")return 0;
  var a=colorAlpha(cs.backgroundColor);
  if(a>=0.95)return a;
  var ga=gradientAlpha(cs.backgroundImage);
  return ga>a?ga:a;
}
function lcaOf(a,b){
  var anc=new Set();
  for(var n=a;n;n=n.parentElement)anc.add(n);
  for(var m=b;m;m=m.parentElement)if(anc.has(m))return m;
  return document.documentElement;
}
function chainOpacity(el,stop){
  var op=1;
  for(var n=el;n&&n!==stop;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(cs.mixBlendMode&&cs.mixBlendMode!=="normal")return 0;
    var o=parseFloat(cs.opacity);
    if(!isNaN(o))op*=o;
    if(op<0.01)return 0;
  }
  return op;
}
function isTopLayer(el){
  try{if(el.matches&&el.matches(":popover-open"))return true;}catch(_){}
  return el.tagName==="DIALOG"&&!!el.open;
}
function createsStacking(el,cs){
  if(isTopLayer(el))return true;
  if(parseFloat(cs.opacity)<1)return true;
  if(cs.transform&&cs.transform!=="none")return true;
  if((cs.translate&&cs.translate!=="none")||(cs.rotate&&cs.rotate!=="none")||(cs.scale&&cs.scale!=="none"))return true;
  if(cs.filter&&cs.filter!=="none")return true;
  if((cs.backdropFilter&&cs.backdropFilter!=="none")||(cs.webkitBackdropFilter&&cs.webkitBackdropFilter!=="none"))return true;
  if(cs.perspective&&cs.perspective!=="none")return true;
  if(cs.clipPath&&cs.clipPath!=="none")return true;
  if(cs.maskImage&&cs.maskImage!=="none")return true;
  if(cs.isolation==="isolate")return true;
  if(cs.mixBlendMode&&cs.mixBlendMode!=="normal")return true;
  if(cs.contain&&/\b(layout|paint|strict|content)\b/.test(cs.contain))return true;
  if(cs.zIndex&&cs.zIndex!=="auto")return true;
  if(cs.willChange&&/\b(transform|opacity|filter|backdrop-filter|clip-path|perspective|z-index)\b/.test(cs.willChange))return true;
  return false;
}
function paintsAboveText(el,stop){
  for(var n=el;n&&n!==stop;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(cs.position!=="static"||createsStacking(n,cs))return true;
  }
  return false;
}
function fixedContained(el){
  for(var n=el.parentElement;n&&n!==document.body&&n!==document.documentElement;n=n.parentElement){
    var cs=getComputedStyle(n);
    if((cs.transform&&cs.transform!=="none")||(cs.translate&&cs.translate!=="none")||(cs.rotate&&cs.rotate!=="none")||(cs.scale&&cs.scale!=="none")||(cs.filter&&cs.filter!=="none")||(cs.backdropFilter&&cs.backdropFilter!=="none")||(cs.webkitBackdropFilter&&cs.webkitBackdropFilter!=="none")||(cs.perspective&&cs.perspective!=="none")||(cs.contain&&/\b(layout|paint|strict|content)\b/.test(cs.contain))||(cs.willChange&&/\b(transform|filter|perspective|backdrop-filter)\b/.test(cs.willChange)))return true;
  }
  return false;
}
function stickyOf(el){for(var n=el;n&&n!==document.body;n=n.parentElement){if(getComputedStyle(n).position==="sticky")return n;}return null;}
function hitStack(px,py){
  var raw=document.elementsFromPoint(px,py),out=[];
  for(var i=0;i<raw.length;i++){var e=raw[i];if(!e.closest||!e.closest(KIT_CHROME))out.push(e);}
  return out;
}
function withPointerEvents(els,fn){
  var lifted=[];
  for(var i=0;i<els.length;i++){
    var e=els[i];
    if(!e||getComputedStyle(e).pointerEvents!=="none")continue;
    for(var n=e;n&&n!==document.documentElement;n=n.parentElement){
      if(getComputedStyle(n).pointerEvents==="none"){
        lifted.push([n,n.style.getPropertyValue("pointer-events"),n.style.getPropertyPriority("pointer-events")]);
        n.style.setProperty("pointer-events","auto","important");
      }
    }
  }
  try{return fn();}finally{
    for(var j=lifted.length-1;j>=0;j--){
      var item=lifted[j];
      if(item[1])item[0].style.setProperty("pointer-events",item[1],item[2]);
      else item[0].style.removeProperty("pointer-events");
    }
  }
}
function spillsOutside(box,stop,dSX,dSY){
  for(var a=box.el;a&&a!==stop;a=a.parentElement){
    var cs=getComputedStyle(a);
    if(cs.display==="inline"||cs.display==="contents")continue;
    var r=a.getBoundingClientRect();
    var al=r.left+dSX,at=r.top+dSY,ar=r.right+dSX,ab=r.bottom+dSY;
    if(box.b>ab+3||box.t<at-3||box.r>ar+3||box.l<al-3)return true;
  }
  return false;
}
function layerKind(cover,underEl){
  var lca=lcaOf(cover,underEl),outOfFlow=false,vpFixed=false,posZ=false,shadow=false;
  for(var n=cover;n&&n!==lca;n=n.parentElement){
    var cs=getComputedStyle(n);
    if(isTopLayer(n)||cs.position==="absolute")outOfFlow=true;
    else if(cs.position==="fixed"){if(fixedContained(n))outOfFlow=true;else vpFixed=true;}
    if(cs.zIndex&&cs.zIndex!=="auto"&&parseFloat(cs.zIndex)>0)posZ=true;
    if((cs.boxShadow&&cs.boxShadow!=="none")||(cs.filter&&/drop-shadow\(/i.test(cs.filter)))shadow=true;
  }
  return {lca:lca,outOfFlow:outOfFlow,vpFixed:vpFixed,posZ:posZ,shadow:shadow};
}
function solidCoverAt(stack,underEl,topEl){
  var iu=stack.indexOf(underEl);
  if(iu===0)return null;
  var limit=iu>0?iu:stack.length,solid=[],rem=1,accEl=null;
  for(var j=0;j<limit;j++){
    var el=stack[j];
    if(el===underEl||el.contains(underEl))continue;
    var lca=lcaOf(el,underEl);
    if(!paintsAboveText(el,lca))continue;
    var op=chainOpacity(el,lca);
    if(op<0.01)continue;
    var a=bgAlpha(getComputedStyle(el));
    if(a*op>=0.95){solid.push(el);}
    else if(op>=0.95&&a>0.02){
      rem*=(1-a);accEl=el;
      if(1-rem>=0.95){solid.push(accEl);rem=1;}
    }
  }
  if(!solid.length)return null;
  var best=null;
  if(topEl){
    for(var i=solid.length-1;i>=0;i--){
      if(solid[i]===topEl||solid[i].contains(topEl)){
        if(layerKind(solid[i],underEl).outOfFlow)return solid[i];
        if(!best)best=solid[i];
      }
    }
    if(best)return best;
  }
  return solid[solid.length-1];
}
function problems(){
  var out={spill:[],clipped:[],unreachable:[],overlap:[],overlapHints:[],offcentre:offcentre(),adrift:adrift()};if(!document.body)return out;
  var all=document.body.querySelectorAll("*"),n=Math.min(all.length,LIMIT),vSpills=[];
  for(var i=0;i<n;i++){
    var e=all[i];if(SKIP.test(e.tagName)||svgPart(e)||e.tagName==="svg")continue;
    var hOver=e.scrollWidth>e.clientWidth+1,vOver=vSpills.length<40&&e.scrollHeight>e.clientHeight+4;
    if(!hOver&&!vOver)continue;
    var cs=getComputedStyle(e);if(/^(inline|contents|none)$/.test(cs.display)||!visible(e))continue;
    var r=e.getBoundingClientRect();
    if(hOver){
      var left=r.left+parseFloat(cs.borderLeftWidth),right=Math.min(r.right-parseFloat(cs.borderRightWidth),left+e.clientWidth);
      var ox=cs.overflowX,scroller=ox==="auto"||ox==="scroll",found;
      if(scroller){
        if(e.scrollLeft<=0&&(found=worst(e,left,right,true))&&out.unreachable.length<SHOWN)out.unreachable.push({element:selector(e),text:said(e),culprit:name(found.node),past:found.past});
      }else{
        var clips=ox==="hidden"||ox==="clip";
        if(!(clips&&cs.textOverflow==="ellipsis")&&(found=worst(e,left,right,false))){
          var list=clips?out.clipped:out.spill;
          if(list.length<SHOWN)list.push({element:selector(e),text:said(e),culprit:name(found.node),past:found.past,width:Math.round(right-left)});
        }
      }
    }
    if(vOver&&cs.overflowY==="visible"&&cs.display!=="table-row"){
      var top=r.top+parseFloat(cs.borderTopWidth),bottom=r.bottom-parseFloat(cs.borderBottomWidth);
      for(var ch=e.firstElementChild;ch&&vSpills.length<40;ch=ch.nextElementSibling){
        if(SKIP.test(ch.tagName)||svgPart(ch))continue;
        var ccs=getComputedStyle(ch);if(ccs.position==="absolute"||ccs.position==="fixed"||ccs.display==="none")continue;
        var cr=ch.getBoundingClientRect();
        if(cr.width>=4&&cr.height>=4&&(cr.bottom>bottom+3||cr.top<top-3))vSpills.push({el:ch,host:e,l:cr.left,t:cr.top,r:cr.right,b:cr.bottom});
      }
    }
  }
  /* Text over text. Each text's line boxes, cut to what its scrolling or clipping boxes show. */
  var clipsOf=new Map(),NONE={l:-1e9,t:-1e9,r:1e9,b:1e9};
  function clipOf(e){
    if(!e||e===document.body||e===document.documentElement)return NONE;
    if(clipsOf.has(e))return clipsOf.get(e);
    var cs=getComputedStyle(e),c=cs.position==="fixed"?NONE:clipOf(e.parentElement);
    if(cs.overflowX!=="visible"||cs.overflowY!=="visible"){var r=e.getBoundingClientRect();c={l:Math.max(c.l,r.left),t:Math.max(c.t,r.top),r:Math.min(c.r,r.right),b:Math.min(c.b,r.bottom)};}
    clipsOf.set(e,c);return c;
  }
  function fixedOf(e){for(;e&&e!==document.body;e=e.parentElement){if(getComputedStyle(e).position==="fixed")return e;}return null;}
  var boxes=[],walker=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t;
  while((t=walker.nextNode())&&boxes.length<6000){
    if(!t.data.trim())continue;var p=t.parentElement;
    if(!p||p.closest("script,style,textarea,svg,noscript,template,select,.gx-tally,.gx-rowbar,.gx-send,.gx-float,.gx-bar-panels")||!visible(p))continue;
    var c=clipOf(p),fixed=fixedOf(p);
    textRects(t).forEach(function(r){
      var b={l:Math.max(r.left,c.l),t:Math.max(r.top,c.t),r:Math.min(r.right,c.r),b:Math.min(r.bottom,c.b)};
      if(b.r-b.l>=1&&b.b-b.t>=1)boxes.push({node:t,el:p,fixed:fixed,l:b.l,t:b.t,r:b.r,b:b.b});
    });
  }
  boxes.sort(function(a,b){return a.t-b.t;});
  var se=document.scrollingElement||document.documentElement,baseSX=se.scrollLeft,baseSY=se.scrollTop,curSX=baseSX,curSY=baseSY;
  function ensureView(l,t,r,b,pinBase){
    if(pinBase){if(curSX!==baseSX||curSY!==baseSY){se.scrollLeft=baseSX;se.scrollTop=baseSY;curSX=se.scrollLeft;curSY=se.scrollTop;}return;}
    var dSX=curSX-baseSX,dSY=curSY-baseSY;
    if(l-dSX>=1&&r-dSX<=innerWidth-1&&t-dSY>=1&&b-dSY<=innerHeight-1)return;
    var cx=(l+r)/2+baseSX,cy=(t+b)/2+baseSY;
    se.scrollTop=Math.max(0,cy-innerHeight/2);
    se.scrollLeft=Math.max(0,cx-innerWidth/2);
    curSX=se.scrollLeft;curSY=se.scrollTop;
  }
  var idMap=new WeakMap(),nextId=1;
  function eid(el){var id=idMap.get(el);if(!id){id=nextId++;idMap.set(el,id);}return id;}
  var seenOver={},seenHint={};
  function pairKey(a,b){var ia=eid(a),ib=eid(b);return ia<ib?ia+"|"+ib:ib+"|"+ia;}
  function judgePair(x,y,il,it,ir,ib){
    var w=ir-il,h=ib-it,dx=Math.min(2,w*0.2),dy=Math.min(2,h*0.2);
    var pts=[[(il+ir)/2,(it+ib)/2],[il+dx,it+dy],[ir-dx,it+dy],[il+dx,ib-dy],[ir-dx,ib-dy]];
    var pin=!!(x.fixed||y.fixed||stickyOf(x.el)||stickyOf(y.el));
    ensureView(il,it,ir,ib,pin);
    var dSX=curSX-baseSX,dSY=curSY-baseSY;
    return withPointerEvents([x.el,y.el],function(){
      var cx=pts[0][0]-dSX,cy=pts[0][1]-dSY;
      var fbTop=y.fixed&&!x.fixed?y:x,fbUnder=fbTop===y?x:y;
      if(cx<0||cx>=innerWidth||cy<0||cy>=innerHeight)return {kind:"overlap",top:fbTop,under:fbUnder,fixed:!!fbTop.fixed};
      var cst=hitStack(cx,cy),ix=cst.indexOf(x.el),iy=cst.indexOf(y.el);
      if(ix<0||iy<0||ix===iy)return {kind:"overlap",top:fbTop,under:fbUnder,fixed:!!fbTop.fixed};
      var top=ix<iy?x:y,under=top===x?y:x;
      var cover=solidCoverAt(cst,under.el,top.el);
      if(!cover)return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};
      for(var pi=1;pi<pts.length;pi++){
        var vx=pts[pi][0]-dSX,vy=pts[pi][1]-dSY;
        if(vx<0||vx>=innerWidth||vy<0||vy>=innerHeight)continue;
        var st=hitStack(vx,vy);
        if(st.indexOf(under.el)>=0){if(!solidCoverAt(st,under.el,top.el))return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};}
        else if(st.indexOf(cover)<0){return {kind:"overlap",top:top,under:under,fixed:!!top.fixed};}
      }
      var info=layerKind(cover,under.el);
      if(info.outOfFlow&&!info.vpFixed)return {kind:"allow"};
      if(info.vpFixed)return {kind:"overlap",top:top,under:under,fixed:true};
      if(spillsOutside(under,info.lca,dSX,dSY)||spillsOutside(top,info.lca,dSX,dSY))return {kind:"overlap",top:top,under:under,fixed:false};
      if(info.posZ&&info.shadow)return {kind:"hint",top:top,under:under,cover:cover};
      return {kind:"overlap",top:top,under:under,fixed:false};
    });
  }
  for(var a=0;a<boxes.length&&(out.overlap.length<SHOWN||out.overlapHints.length<SHOWN);a++){
    var x=boxes[a];
    for(var k=a+1;k<boxes.length&&boxes[k].t<x.b;k++){
      var y=boxes[k];if(y.node===x.node)continue;
      var il=Math.max(x.l,y.l),it=Math.max(x.t,y.t),ir=Math.min(x.r,y.r),ib=Math.min(x.b,y.b);
      var w=ir-il,h=ib-it;
      if(w<=2||h<=0)continue;
      var smallH=Math.min(x.b-x.t,y.b-y.t),smallA=Math.min((x.r-x.l)*(x.b-x.t),(y.r-y.l)*(y.b-y.t));
      if(h<0.4*smallH||w*h<0.2*smallA)continue;
      var pk=pairKey(x.el,y.el);
      if(seenOver[pk])continue;
      var verdict=judgePair(x,y,il,it,ir,ib);
      if(verdict.kind==="allow")continue;
      if(verdict.kind==="hint"){
        if(!seenHint[pk]&&out.overlapHints.length<SHOWN){
          seenHint[pk]=1;
          out.overlapHints.push({element:selector(verdict.cover),text:textSaid(verdict.top.node),other:selector(verdict.under.el),otherText:textSaid(verdict.under.node)});
        }
        continue;
      }
      seenOver[pk]=1;
      if(out.overlap.length<SHOWN)out.overlap.push({element:selector(verdict.top.el),text:textSaid(verdict.top.node),fixed:!!verdict.fixed,other:selector(verdict.under.el),otherText:textSaid(verdict.under.node)});
      if(out.overlap.length>=SHOWN&&out.overlapHints.length>=SHOWN)break;
    }
  }
  /* Solid normal-flow boxes that spilled vertically out of their container over other text (even with empty padding). */
  for(var si=0;si<vSpills.length&&out.overlap.length<SHOWN;si++){
    var sp=vSpills[si];
    for(var bi=0;bi<boxes.length&&out.overlap.length<SHOWN;bi++){
      var tb=boxes[bi];
      if(tb.b<=sp.t)continue;if(tb.t>=sp.b)break;
      if(tb.fixed||sp.host.contains(tb.el)||tb.el.contains(sp.host))continue;
      var il2=Math.max(sp.l,tb.l),it2=Math.max(sp.t,tb.t),ir2=Math.min(sp.r,tb.r),ib2=Math.min(sp.b,tb.b);
      var w2=ir2-il2,h2=ib2-it2;
      if(w2<=2||h2<=0)continue;
      var tbH=tb.b-tb.t,tbA=(tb.r-tb.l)*tbH;
      if(h2<0.4*tbH||w2*h2<0.2*tbA)continue;
      var spk=pairKey(sp.el,tb.el);
      if(seenOver[spk])continue;
      ensureView(il2,it2,ir2,ib2,!!stickyOf(tb.el));
      var dSX2=curSX-baseSX,dSY2=curSY-baseSY;
      var coveredBySpill=withPointerEvents([sp.el,tb.el],function(){
        var cx2=(il2+ir2)/2-dSX2,cy2=(it2+ib2)/2-dSY2;
        if(cx2<0||cx2>=innerWidth||cy2<0||cy2>=innerHeight)return false;
        var st2=hitStack(cx2,cy2),cov=solidCoverAt(st2,tb.el,sp.el);
        return !!(cov&&(cov===sp.el||sp.el.contains(cov)||cov.contains(sp.el))&&!layerKind(cov,tb.el).outOfFlow);
      });
      if(coveredBySpill){
        seenOver[spk]=1;
        out.overlap.push({element:selector(sp.el),text:said(sp.el),fixed:false,other:selector(tb.el),otherText:textSaid(tb.node)});
      }
    }
  }
  if(curSX!==baseSX||curSY!==baseSY){se.scrollLeft=baseSX;se.scrollTop=baseSY;}
  /* The send bar has a row of its own at the top of the page, or flat on a phone's bottom edge (CDXC:SessionChat 2026-12-23 DECISION in kit/send_bar.js), so it covers no text or control where it rests: with the page at its start for the row at the top, at its end for the one at the bottom (between the two, the page scrolls behind it). Submit on a computer may float over the page until its end, where it has a strip of its own (CDXC:SessionChat 2026-12-25 DECISION there). The answered pill and the list bar of older kits rest at the end. */
  Array.prototype.forEach.call(document.querySelectorAll(".gx-tally,.gx-rowbar,body>.gx-send,.gx-float"),function(pill){
  if(pill&&visible(pill)){
    var atEnd=!pill.classList.contains("gx-send")||document.documentElement.getAttribute("data-gx-bar")==="bottom";
    var se=document.scrollingElement||document.documentElement,was=se.scrollTop;se.scrollTop=atEnd?se.scrollHeight:0;
    var q=pill.getBoundingClientRect(),hit=null;
    var covers=function(r){return Math.min(q.right,r.right)-Math.max(q.left,r.left)>2&&Math.min(q.bottom,r.bottom)-Math.max(q.top,r.top)>2;};
    Array.prototype.some.call(document.querySelectorAll("button,a[href],input,select,textarea,label,[role=button]"),function(e){
      if(pill.contains(e)||!visible(e))return false;var r=e.getBoundingClientRect();if(r.width&&r.height&&covers(r)){hit=e;return true;}return false;
    });
    if(!hit){var w2=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t2;
      while(!hit&&(t2=w2.nextNode())){var p2=t2.parentElement;if(!t2.data.trim()||!p2||pill.contains(p2)||p2.closest("script,style,noscript,template")||!visible(p2))continue;if(textRects(t2).some(covers))hit=p2;}}
    se.scrollTop=was;
    if(hit&&out.overlap.length<SHOWN)out.overlap.push({element:selector(pill),text:pill.textContent.trim(),fixed:true,other:selector(hit),otherText:hit.textContent.trim().slice(0,60),end:atEnd});
  }
  });
  out.ink=ink();
  return out;
}
function painted(e){
  if(/^(IMG|SVG|CANVAS|VIDEO|IFRAME|PICTURE)$/i.test(e.tagName)||e.shadowRoot)return true;
  var cs=getComputedStyle(e),b=rgba(cs.backgroundColor);
  return !!(b&&b.a>0.02)||cs.backgroundImage!=="none"||cs.boxShadow!=="none"||(parseFloat(cs.borderLeftWidth)>0&&parseFloat(cs.borderRightWidth)>0);
}
function collect(e,into){
  Array.prototype.forEach.call(e.children,function(c){
    if(SKIP.test(c.tagName)||/^(P|H[1-6]|BUTTON|A|UL|OL|TABLE|PRE|GX-QUESTION)$/.test(c.tagName)||!visible(c))return;
    var cs=getComputedStyle(c);if(cs.position==="absolute"||cs.position==="fixed")return;
    if(painted(c)){var r=c.getBoundingClientRect();if(r.width>=240&&r.height>=80)into.push(r);}
    else collect(c,into);
  });
}
/* Blocks of a wide band whose mockups (the outermost painted boxes or pictures of a mockup's size) leave one side empty. Text and small controls may start at the left; a mockup that does so beside empty room looks lost. */
function offcentre(){
  var found=[];
  Array.prototype.forEach.call(document.querySelectorAll("gx-wide>*,gx-wide>.gx-options>*"),function(e){
    if(found.length>=SHOWN||!visible(e)||e.matches(".gx-options"))return;
    var cs=getComputedStyle(e),r=e.getBoundingClientRect();
    var left=r.left+parseFloat(cs.borderLeftWidth)+parseFloat(cs.paddingLeft),right=r.right-parseFloat(cs.borderRightWidth)-parseFloat(cs.paddingRight);
    var boxes=[];collect(e,boxes);if(!boxes.length)return;
    var l=Math.min.apply(null,boxes.map(function(b){return b.left;})),t=Math.max.apply(null,boxes.map(function(b){return b.right;}));
    var before=l-left,after=right-t;
    if(t-l>=(right-left)*0.8||Math.abs(before-after)<80)return;
    found.push({element:selector(e),text:said(e),width:Math.round(right-left),filled:Math.round(t-l),left:Math.round(before),right:Math.round(after)});
  });
  return found;
}
/* Words and controls left behind at the edge of a block wider than the text column, while the column and the block's own mockups start further right. The kit lines these up inside a wide band (`alignLeads`, visual_pages/fit.rs), so this finds what the page's own CSS keeps there. */
function adrift(){
  var found=[],page=document.querySelector("gx-page,gx-questions:not([data-gx-seen])")||document.body,ps=getComputedStyle(page),tracks=ps.gridTemplateColumns.split(/\s+/);
  if(ps.display!=="grid"||tracks.length!==3)return found;
  var start=page.getBoundingClientRect().left+parseFloat(ps.borderLeftWidth)+parseFloat(ps.paddingLeft)+parseFloat(tracks[0]),column=parseFloat(tracks[1]);
  function visit(e,depth){
    if(found.length>=SHOWN||SKIP.test(e.tagName)||svgPart(e)||!visible(e))return;
    var cs=getComputedStyle(e),r=e.getBoundingClientRect();
    if(e!==page){
      if(painted(e)||cs.position==="absolute"||cs.position==="fixed"||cs.overflowX==="auto"||cs.overflowX==="scroll"||e.matches("gx-question,.gx-options,.gx-grid,p,h1,h2,h3,h4,h5,h6,ul,ol,table,pre"))return;
      if(r.left<start-40&&r.width>column+40&&(/^(block|flow-root)$/.test(cs.display)||(cs.display==="flex"&&cs.flexDirection==="column")||(cs.display==="grid"&&cs.gridTemplateColumns.split(/\s+/).length<2)))leads(e,r);
    }
    if(depth<8)Array.prototype.forEach.call(e.children,function(c){visit(c,depth+1);});
  }
  function leads(e,box){
    var boxes=[];collect(e,boxes);if(!boxes.length)return;
    var from=Math.min(start,Math.min.apply(null,boxes.map(function(b){return b.left;})));
    Array.prototype.forEach.call(e.children,function(c){
      if(found.length>=SHOWN||SKIP.test(c.tagName)||svgPart(c)||!visible(c)||c.matches("table,pre,gx-tabs"))return;
      var look=getComputedStyle(c),inside=[],r=c.getBoundingClientRect();if(look.position==="absolute"||look.position==="fixed"||look.textAlign==="center")return;
      if(painted(c)&&r.width>=240&&r.height>=80)return;
      collect(c,inside);if(inside.length)return;
      var left=Infinity,right=-Infinity,w=document.createTreeWalker(c,NodeFilter.SHOW_TEXT),t;
      while((t=w.nextNode()))if(t.data.trim())textRects(t).forEach(function(x){left=Math.min(left,x.left);right=Math.max(right,x.right);});
      if(left>=from-40||Math.abs((left-box.left)-(box.right-right))<24)return;
      found.push({element:selector(c),text:said(c),past:Math.round(from-left)});
    });
  }
  visit(page,0);
  return found;
}
/* How much of the page's own text a reader can see (characters, spaces aside): text that is hidden, see-through, the colour of what is behind it, or placed off the page does not count; the kit's own controls are left out. `media` is whether a picture, chart or frame shows. */
function ink(){
  var KIT=".gx-theme-switch,#gx-tip,#gx-peek,#gx-layout-notice,.gx-outside-bar,.gx-tally,.gx-rowbar,gx-questions[data-gx-seen]";
  var de=document.documentElement,W=Math.max(de.scrollWidth,de.clientWidth),H=Math.max(de.scrollHeight,document.body.scrollHeight),sx=scrollX,sy=scrollY;
  var total=0,seen=0,w=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT),t;
  while((t=w.nextNode())){
    var chars=t.data.replace(/\s+/g,"").length;if(!chars)continue;var p=t.parentElement;
    if(!p||p.closest("script,style,noscript,template,textarea,select,title")||p.closest(KIT))continue;
    total+=chars;
    if(!visible(p)||!inked(p))continue;
    if(textRects(t).some(function(r){var x=r.left+sx,y=r.top+sy;return x+r.width>0&&y+r.height>0&&x<W&&y<H;}))seen+=chars;
  }
  var media=Array.prototype.some.call(document.body.querySelectorAll("img,svg,canvas,video,iframe,object,embed"),function(m){
    if(m.closest(KIT)||!visible(m))return false;var r=m.getBoundingClientRect();return r.width>=24&&r.height>=24;
  });
  return {text:total,shown:seen,media:media};
}
function rgba(c){
  var m=/^rgba?\(([^)]*)\)$/.exec((c||"").trim());if(!m)return null;
  var v=m[1].split(/[\s,\/]+/).filter(Boolean).map(parseFloat);if(v.length<3||v.some(isNaN))return null;
  return {r:v[0],g:v[1],b:v[2],a:v.length>3?v[3]:1};
}
function lum(c){return [c.r,c.g,c.b].map(function(x){x/=255;return x<=0.03928?x/12.92:Math.pow((x+0.055)/1.055,2.4);}).reduce(function(s,x,i){return s+x*[0.2126,0.7152,0.0722][i];},0);}
/* Whether the text of `e` is drawn in a colour that stands out from the solid colour behind it. A colour the check cannot read counts as drawn. */
function inked(e){
  var cs=getComputedStyle(e),fill=rgba(cs.webkitTextFillColor)||rgba(cs.color);
  if(!fill)return true;if(fill.a<0.15)return false;
  var back=null;
  for(var n=e;n;n=n.parentElement){
    var ns=getComputedStyle(n),b=rgba(ns.backgroundColor);
    if(n!==document.documentElement&&ns.backgroundImage&&ns.backgroundImage!=="none")return true;
    if(b&&b.a>=0.9){back=b;break;}
  }
  if(!back)return true;
  var a=lum(fill),b2=lum(back);return (Math.max(a,b2)+0.05)/(Math.min(a,b2)+0.05)>=1.15;
}
});
}"###;
