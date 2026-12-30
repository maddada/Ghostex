//! The kit's phone fit: every published page holds up on a phone (360–430px) whatever its own CSS
//! does, the way the theme makes every page follow light and dark.
//! Whenever you change `FIT_STYLE` or `FIT_SCRIPT`, bump `KIT_REV` in
//! `server/src/visual_pages/builtin.rs` so relayed pages from older connected computers pick up
//! the change even within the same release version.
//!
//! The style narrows the template's gutters on a small screen, keeps the phone's browser from
//! inflating text, lets pictures shrink to the column (a tap opens them full size in the phone's
//! viewer), and keeps the question card's footer on one row. The script then fits what the page's
//! own CSS left too wide, in this order, and again whenever the window's width changes:
//!
//! 1. A small pill or chip whose text wrapped (`SPX-` over `123`) stays on one line.
//! 2. At any width, a `.gx-options` or `.gx-grid` row whose cards hold a mockup (a `.gx-frame`) or
//!    content wider than their column gets a wider minimum column, so it puts fewer cards side by
//!    side (one per row when even one does not fit) instead of cutting or scrolling the mockups;
//!    a `.gx-stats` row whose values would break mid-word puts fewer stats on a row.
//! 3. On a phone, a multi-column grid whose content no longer fits stacks into one column.
//! 4. A block still wider than its column scrolls sideways inside its own box, with a fade on the
//!    edge that has more, so the page itself never scrolls sideways. A block whose own box is wider
//!    than the column (a fixed-width device frame) is wrapped in a scroller, so it keeps its real
//!    size instead of being squashed. A scroller that centres its content centres it only while it
//!    fits (`safe center`), so a wide mockup's left side can still be scrolled to.
//!
//! 5. In a wide band, the tab bar, words and buttons above or under a mockup that is narrower than
//!    the band start where the page's text does, or at the mockup's left edge when that is further
//!    left, instead of at the band's own far left.
//!
//! The style also keeps every `.gx-frame` inside its column whatever width the page gave it (the
//! frame is what scrolls; its mockup keeps its own width inside it).
//!
//! What it did is kept in `window.__ghostexFit` (`stacked`, `widened`, `nowrap`, `scroll`,
//! `aligned`, `overflow`), which `ghostex visual check` reads to tell the agent what to fix in its page.
//!
//! CDXC:SessionChat 2026-10-28 DECISION:
//! User, on an agent's page opened on their Android phone (a column two thirds of the screen wide, mockups running off the right edge, pills breaking mid-word, a narrow question card): "The inline html u sent doesn't look good at phone at all please fix this for customers and all future inline htmls like we did previously for light dark etc". So the kit fits every page to a phone instead of trusting each agent's CSS.
//! CDXC:SessionChat 2026-10-28 WHY:
//! The phone's page sheet is an Android WebView in overview mode (react-native-webview's `scalesPageToFit`, on by default): when anything makes the document wider than the screen it zooms the whole page out to fit, and Chrome's text autosizer then inflates the text, which is what made the column narrow and the pills wrap. So the page must never be wider than the screen: a too-wide block scrolls inside its own box (the user's standing rule for mockups: "horizontal scrolling is fine, a squashed or wrapped screen is broken"), rather than being scaled down, which would turn 13px mockup text into unreadable 7px text; and on a phone the root clips sideways overflow as the last guard.
//! CDXC:SessionChat 2026-11-15 DECISION:
//! User, with a screenshot of a page on their Android foldable (two option cards side by side where their mockups did not fit, so the mockups ran past the cards' edges and were cut, and the kit then made the whole row scroll sideways; stat values drawn over each other): "Please also make sure inline htmls don't look like this where stuff is over flowing and overlapping." The page had set its frames' `min-width` to its mockup's width, wider than its column at that size (about 750 CSS px). Fixed at the cause for every page, at every width rather than only on a phone: a `.gx-frame` never grows past its column (the page's own `min-width` loses), an options or cards row gives each column the width its widest mockup needs so it wraps to fewer columns, and the kit's stat values wrap (kit.rs).
//! CDXC:LivePages 2026-12-27 DECISION:
//! User, of a page whose tab bar started far left of the text while the headings and the mockups under it were centred: "bug in this live page. please fix for future live pages somehow if possible". A block of a wide band grows to the whole band when its mockups wrap (a wrapped flex row is as wide as the room it got), so its left edge says nothing about where its content starts. Only the drawn boxes do, which CSS cannot read, so `alignLeads` measures them. A tab bar takes one place that suits every tab, so it never moves under the pointer when a tab is pressed.
//! SEE-ALSO: kit.rs (the template's column and the question card), apps/mobile/app/src/chat/native/cards/PageSheet.tsx (the phone's page sheet), server/src/ghostex_cli/visual_page_check/ (reads `window.__ghostexFit`), server/src/ghostex_cli/visual_guide.md (teaches agents to write pages that need none of this).

/// The fit's look; after the kit's style, so its narrow-screen rules win over the kit's defaults.
pub(super) const FIT_STYLE: &str = r#"<style id="ghostex-fit">
html{-webkit-text-size-adjust:100%;text-size-adjust:100%}
/* CDXC:SessionChat 2026-12-13 WHY:
   The kit's layout tags stay undefined. Outrank page fallbacks like gx-page:not(:defined)
   so the grid still places normal content in its centre track and gx-wide across all three. */
html:not([data-gx-app]) :is(gx-page,gx-questions):not([hidden],[data-gx-seen]){display:grid}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(img,video,canvas){max-width:100%;height:auto}
.gx-send-status{flex:1 1 0}
.gx-ask-changes{flex:none}
.gx-send-button{flex:0 1 auto;min-width:0}
.gx-send-button>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.gx-fit-nowrap{white-space:nowrap!important;flex-shrink:0!important}
.gx-fit-stack{grid-template-columns:minmax(0,1fr)!important}
.gx-fit-grow{min-width:max-content!important}
.gx-fit-scroll{overflow-x:auto!important;overscroll-behavior-x:contain;max-width:100%;min-width:0;box-sizing:border-box}
.gx-fit-safe{justify-content:safe center!important}
@media screen{.gx-fit-lead{margin-left:var(--gx-fit-lead)!important;max-width:var(--gx-fit-lead-width)!important;box-sizing:border-box}}
.gx-frame{overscroll-behavior-x:contain;min-width:0!important;max-width:100%!important;box-sizing:border-box}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(iframe,pre,table){max-width:100%}
.gx-send-status{min-width:20px}
.gx-more-right{-webkit-mask-image:linear-gradient(90deg,#000 calc(100% - 36px),transparent);mask-image:linear-gradient(90deg,#000 calc(100% - 36px),transparent)}
.gx-more-left{-webkit-mask-image:linear-gradient(90deg,transparent,#000 36px);mask-image:linear-gradient(90deg,transparent,#000 36px)}
.gx-more-left.gx-more-right{-webkit-mask-image:linear-gradient(90deg,transparent,#000 36px,#000 calc(100% - 36px),transparent);mask-image:linear-gradient(90deg,transparent,#000 36px,#000 calc(100% - 36px),transparent)}
@media (max-width:600px){
:where(:root){--gx-gutter:16px}
html{overflow-x:clip}
body:has(>gx-page,>gx-questions){padding-left:0!important;padding-right:0!important;margin-left:0!important;margin-right:0!important}
gx-page,gx-questions{padding:32px 0 56px;row-gap:18px}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen]))){padding:32px 0 56px;row-gap:18px;margin-left:0!important;margin-right:0!important}
:where(html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>main){row-gap:18px}
html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))>:has(>gx-wide){row-gap:18px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h1){font-size:26px}
:where(gx-page,gx-questions,html:not([data-gx-app])>body:not(:has(gx-page,gx-questions:not([data-gx-seen])))) :where(h2){margin-top:18px;font-size:20px}
.gx-lede{font-size:16px}
gx-question{padding:12px 12px 12px}
.gx-choice{gap:10px;padding:10px 32px 10px 10px}
.gx-send{gap:8px;padding:10px 12px}
.gx-ask-changes,.gx-send-button{padding:0 10px}
[data-question][data-choice]:not(h1,h2,h3,h4,h5,h6,[data-gx-solo]){padding:10px}
:where([data-question][data-choice]:not(h1,h2,h3,h4,h5,h6,[data-gx-solo])){max-width:calc(100% - 24px)}
}
</style>"#;

/// The fit's behaviour (see the module comment). It runs once the kit has built the questions, again
/// after pictures and fonts load, and whenever the window's width changes, each time from a clean
/// page: what it changed the last time is put back first.
pub(super) const FIT_SCRIPT: &str = r##"<script>(function(){
/* CDXC:SessionChat 2026-12-26 WHY:
   User: "When I open a live page on the phone app, so the HTML appears and it's like very narrow on the left for a while, for like two seconds and then it like expands to fill the whole width". Until the fit below has run (once the whole page has arrived) one wide table is enough for Android's web view to zoom the page out, unless the page's viewport line forbids it; many pages' own line only says `width=device-width`. So the line is completed as the parser reads it, before anything is laid out. A page that asks for another width keeps it. */
(function(){
  function complete(m){
    var parts=(m.getAttribute("content")||"").split(/[,;]/).map(function(p){return p.trim();}).filter(Boolean);
    function has(key){return parts.some(function(p){return p.split("=")[0].trim().toLowerCase()===key;});}
    if(has("width")&&!parts.some(function(p){return /^width\s*=\s*device-width$/i.test(p);}))return;
    var before=parts.length;
    if(!has("width"))parts.push("width=device-width");
    if(!has("initial-scale"))parts.push("initial-scale=1");
    if(!has("minimum-scale"))parts.push("minimum-scale=1");
    if(parts.length>before)m.setAttribute("content",parts.join(", "));
  }
  function all(){Array.prototype.forEach.call(document.querySelectorAll('meta[name="viewport" i]'),complete);}
  all();
  if(document.readyState!=="loading")return;
  var seen=new MutationObserver(all);seen.observe(document.documentElement,{childList:true,subtree:true});
  document.addEventListener("DOMContentLoaded",function(){seen.disconnect();all();});
})();
var MARK="data-gx-fit",PHONE=640,CHIP_CHARS=24,lastWidth=-1,queued=0,running=false,watched=new WeakSet();
var report={width:0,autoColumn:false,stacked:[],widened:[],nowrap:[],scroll:[],aligned:[],overflow:[]};
window.__ghostexFit=report;
function isAutoColumn(){return !document.documentElement.hasAttribute("data-gx-app")&&!document.querySelector("gx-page,gx-questions:not([data-gx-seen])");}
function isAutoWrapper(e){return isAutoColumn()&&e.parentElement===document.body&&!!e.querySelector(":scope>gx-wide");}
function name(e){var s=e.tagName.toLowerCase(),c=typeof e.className==="string"?e.className.trim().split(/\s+/).filter(function(x){return x&&!/^gx-(fit|more)/.test(x);}).slice(0,2):[];return e.id?s+"#"+e.id:c.length?s+"."+c.join("."):s;}
function said(e){var t=(e.textContent||"").replace(/\s+/g," ").trim();return t.length>40?t.slice(0,39)+"…":t;}
function entry(e){return{element:name(e),text:said(e)};}
/* The kit's own parts already fit; only the page's own markup is fitted. */
function kitOwned(e){return !!(e.closest&&e.closest("gx-question,.gx-send,.gx-bar-panels,.gx-float,.gx-change-drawer,.gx-notes-drawer,.gx-theme-switch,#gx-tip,#gx-who,#gx-who-shade,#gx-used,#gx-layout-notice,#gx-answered,.gx-outside-bar,.gx-seg,.gx-tally,.gx-tally-room"));}
function undo(){
  Array.prototype.forEach.call(document.querySelectorAll("["+MARK+"]"),function(e){
    if(e.getAttribute(MARK)==="wrap"){var child=e.firstElementChild;if(child)e.replaceWith(child);else e.remove();return;}
    var v=e.getAttribute(MARK+"-var");
    if(v){var was=e.getAttribute(MARK+"-was");if(was)e.style.setProperty(v,was);else e.style.removeProperty(v);e.removeAttribute(MARK+"-var");e.removeAttribute(MARK+"-was");}
    e.style.removeProperty("--gx-fit-lead");e.style.removeProperty("--gx-fit-lead-width");
    e.classList.remove("gx-fit-nowrap","gx-fit-stack","gx-fit-scroll","gx-fit-grow","gx-fit-safe","gx-fit-lead","gx-more-left","gx-more-right");e.removeAttribute(MARK);
  });
}
function mark(e,kind){if(!e.hasAttribute(MARK))e.setAttribute(MARK,kind);}
function painted(e){var cs=getComputedStyle(e),bg=cs.backgroundColor;return parseFloat(cs.borderTopWidth)>0||parseFloat(cs.borderTopLeftRadius)>=4||(!!bg&&bg!=="transparent"&&!/,\s*0\)$/.test(bg));}
/* The outermost short inline box or flex item around a text: a pill, a chip, a badge. */
function chipOf(text,anyLook){
  var e=text.parentElement,chip=null,chrome=anyLook;
  while(e&&e!==document.body&&(e.textContent||"").trim().length<=CHIP_CHARS){
    var d=getComputedStyle(e).display,p=e.parentElement,pd=p&&getComputedStyle(p);
    if(/^inline-(flex|block|grid)$/.test(d)||(pd&&/flex$/.test(pd.display)&&pd.flexDirection.indexOf("row")===0)){chip=e;chrome=chrome||painted(e);}
    e=p;
  }
  return chip&&chrome?chip:null;
}
function wraps(text){var r=document.createRange();r.selectNodeContents(text);var rects=r.getClientRects(),top=null;for(var i=0;i<rects.length;i++){if(!rects[i].width)continue;if(top===null)top=rects[i].top;else if(Math.abs(rects[i].top-top)>2)return true;}return false;}
/* A wrapped label counts when it looks like a pill (a border, a fill or round corners); inside a block that scrolls sideways, where there is room, any short label does. */
function keepChipsWhole(root,anyLook){
  var walker=document.createTreeWalker(root,NodeFilter.SHOW_TEXT),text,seen=0,chips=[];
  while((text=walker.nextNode())&&seen<6000){
    var t=text.data.trim();if(!t||t.length>CHIP_CHARS)continue;seen++;
    var parent=text.parentElement;if(!parent||parent.closest("script,style,textarea,svg,pre,code")||kitOwned(parent))continue;
    if(!/\s|-/.test(t)||!wraps(text))continue;
    var chip=chipOf(text,anyLook);if(chip&&chips.indexOf(chip)<0)chips.push(chip);
  }
  chips.forEach(function(chip){chip.classList.add("gx-fit-nowrap");mark(chip,"nowrap");report.nowrap.push(entry(chip));});
}
function columns(e){var v=getComputedStyle(e).gridTemplateColumns;return v&&v!=="none"?v.split(/\s+(?![^(]*\))/).length:0;}
function overflows(e){return e.scrollWidth>e.clientWidth+1;}
/* How much wider than now a card must be for what it holds: its mockups' full width (a frame's children, measured from the leftmost to the rightmost, since a centred row reaches past both edges) and anything else reaching past its edge. 0 when it fits. */
function extraFor(card){
  var extra=Math.max(0,card.scrollWidth-card.clientWidth);
  Array.prototype.forEach.call(card.querySelectorAll(".gx-frame"),function(f){
    var left=Infinity,right=-Infinity;
    Array.prototype.forEach.call(f.children,function(c){var r=c.getBoundingClientRect();if(!r.width)return;left=Math.min(left,r.left);right=Math.max(right,r.right);});
    if(right<=left)return;
    var cs=getComputedStyle(f),want=right-left+parseFloat(cs.paddingLeft)+parseFloat(cs.paddingRight);
    extra=Math.max(extra,want-f.clientWidth);
  });
  return extra>1?extra:0;
}
/* Gives a row's columns a minimum of `need` px through its `v` variable when that puts fewer columns side by side; else leaves it (already one column: a mockup scrolls in its frame, a long word wraps). */
function widen(g,v,need){
  var was=g.style.getPropertyValue(v),before=columns(g);
  g.style.setProperty(v,Math.ceil(need)+"px");
  if(columns(g)>=before){if(was)g.style.setProperty(v,was);else g.style.removeProperty(v);return;}
  g.setAttribute(MARK+"-var",v);g.setAttribute(MARK+"-was",was);mark(g,"widen");report.widened.push(entry(g));
}
/* Rows of options or cards whose columns are too narrow for what a card holds get a minimum column that fits it, so the row wraps to fewer columns; a row of stats gets columns as wide as its longest word, so values wrap between words. The row's own `min(100%, …)` keeps one column from growing past the row. */
function widenColumns(){
  Array.prototype.forEach.call(document.querySelectorAll(".gx-options,.gx-grid"),function(g){
    if(kitOwned(g)||getComputedStyle(g).display.indexOf("grid")<0)return;
    var need=0;
    Array.prototype.forEach.call(g.children,function(c){var extra=extraFor(c);if(extra)need=Math.max(need,c.getBoundingClientRect().width+extra);});
    if(need)widen(g,g.classList.contains("gx-options")?"--gx-option-min":"--gx-grid-min",need);
  });
  Array.prototype.forEach.call(document.querySelectorAll(".gx-stats"),function(g){
    if(kitOwned(g)||getComputedStyle(g).display.indexOf("grid")<0||columns(g)<2)return;
    var need=0;
    Array.prototype.forEach.call(g.children,function(c){
      var now=c.getBoundingClientRect().width,width=c.style.width;
      c.style.width="min-content";var least=c.getBoundingClientRect().width;c.style.width=width;
      if(least>now+1)need=Math.max(need,least);
    });
    if(need)widen(g,"--gx-stat-min",need);
  });
}
/* A scroller that centres its content would put a too-wide mockup's left part where no scrolling reaches; `safe center` centres only what fits. */
function safeCentres(){
  var all=document.body.querySelectorAll("*"),n=Math.min(all.length,8000);
  for(var i=0;i<n;i++){
    var e=all[i];if(!scrolls(e))continue;
    var cs=getComputedStyle(e);if(/(flex|grid)$/.test(cs.display)&&cs.justifyContent==="center"){e.classList.add("gx-fit-safe");mark(e,"safe");}
  }
}
/* On a phone, side-by-side columns that no longer fit become one column. The layout width, not `innerWidth`, which a zoomed-out phone page reports as wider. */
function stackGrids(){
  if(document.documentElement.clientWidth>PHONE)return;
  var all=document.body.querySelectorAll("*"),n=Math.min(all.length,8000);
  for(var i=0;i<n;i++){
    var e=all[i];if(/^(GX-PAGE|GX-QUESTIONS|GX-WIDE|SCRIPT|STYLE|SVG)$/i.test(e.tagName)||kitOwned(e)||isAutoWrapper(e))continue;
    var d=getComputedStyle(e).display;if(d!=="grid"&&d!=="inline-grid")continue;
    if(columns(e)<2||e.children.length<2||!overflows(e))continue;
    e.classList.add("gx-fit-stack");mark(e,"stack");report.stacked.push(entry(e));
  }
}
function scrolls(e){var o=getComputedStyle(e).overflowX;return o==="auto"||o==="scroll";}
function clips(e){var o=getComputedStyle(e).overflowX;return o==="hidden"||o==="clip";}
/* How wide a child of the container may be: the template's column, a wide band's width, or the body's. */
function room(container){
  var cs=getComputedStyle(container);
  if(/^GX-(PAGE|QUESTIONS)$/.test(container.tagName)||(isAutoColumn()&&(container===document.body||isAutoWrapper(container))&&cs.display==="grid")){var tracks=cs.gridTemplateColumns.split(/\s+/);if(tracks.length===3)return parseFloat(tracks[1]);}
  return container.clientWidth-parseFloat(cs.paddingLeft)-parseFloat(cs.paddingRight);
}
/* Inside a block that scrolls sideways, rows keep their real width: short labels stay on one line, and a row grows to hold its items so its own border and fill reach past the screen with them. */
function unsquash(scroller){
  keepChipsWhole(scroller,true);
  Array.prototype.forEach.call(scroller.querySelectorAll("*"),function(e){
    var cs=getComputedStyle(e);if(cs.display!=="flex"||cs.flexDirection.indexOf("row")!==0||cs.flexWrap!=="nowrap"||kitOwned(e))return;
    if(overflows(e)){e.classList.add("gx-fit-grow");mark(e,"grow");}
  });
}
function fade(e){
  if(!watched.has(e)){watched.add(e);e.addEventListener("scroll",function(){shade(e);},{passive:true});}
  shade(e);
}
function shade(e){var max=e.scrollWidth-e.clientWidth;e.classList.toggle("gx-more-left",max>1&&e.scrollLeft>1);e.classList.toggle("gx-more-right",max>1&&e.scrollLeft<max-1);}
function contain(){
  var containers=Array.prototype.slice.call(document.querySelectorAll("gx-page,gx-questions:not([data-gx-seen]),gx-wide"));
  if(isAutoColumn()&&document.body){
    containers.push(document.body);
    Array.prototype.forEach.call(document.body.children,function(c){if(isAutoWrapper(c))containers.push(c);});
  }else if(!containers.length&&document.body)containers=[document.body];
  containers.forEach(function(container){
    var width=room(container);
    Array.prototype.slice.call(container.children).forEach(function(c){
      if(/^(SCRIPT|STYLE|TEMPLATE|GX-WIDE|LINK|META)$/.test(c.tagName)||kitOwned(c)||isAutoWrapper(c))return;
      var cs=getComputedStyle(c);if(cs.display==="none"||cs.position==="absolute"||cs.position==="fixed")return;
      if(scrolls(c)){mark(c,"fade");fade(c);return;}
      if(clips(c))return;
      if(c.getBoundingClientRect().width>width+1){
        var wrap=document.createElement("div");wrap.className="gx-fit-scroll";wrap.setAttribute(MARK,"wrap");
        c.before(wrap);wrap.append(c);report.scroll.push(entry(c));unsquash(wrap);fade(wrap);
      }else if(overflows(c)){c.classList.add("gx-fit-scroll");mark(c,"scroll");report.scroll.push(entry(c));unsquash(c);fade(c);}
    });
  });
  Array.prototype.forEach.call(document.querySelectorAll(".gx-frame,pre"),function(e){if(!e.hasAttribute(MARK)){mark(e,"fade");}fade(e);});
}
/* Where the drawn content of `e` starts and ends: its outermost painted boxes, pictures and tables of a mockup's size. Null when it holds only words and small controls. */
function drawn(e){
  if(e.nodeType!==1||/^(SCRIPT|STYLE|TEMPLATE|P|H[1-6]|BUTTON|A|UL|OL)$/.test(e.tagName))return null;
  var cs=getComputedStyle(e);if(cs.display==="none"||cs.visibility==="hidden"||cs.position==="absolute"||cs.position==="fixed")return null;
  var r=e.getBoundingClientRect();
  if(/^(IMG|SVG|CANVAS|VIDEO|IFRAME|PICTURE|TABLE|PRE|GX-QUESTION)$/i.test(e.tagName)||e.shadowRoot||painted(e)||cs.backgroundImage!=="none"||cs.boxShadow!=="none")return r.width>=200&&r.height>=60?{left:r.left,right:r.right}:null;
  var all=null;
  Array.prototype.forEach.call(e.children,function(c){var d=drawn(c);if(d)all=all?{left:Math.min(all.left,d.left),right:Math.max(all.right,d.right)}:d;});
  return all;
}
/* The words and controls of `e` as drawn, whatever the width of the boxes around them. */
function inkOf(e){
  var all=null,range=document.createRange();
  function add(r){if(r.width<1||r.height<1)return;all=all?{left:Math.min(all.left,r.left),right:Math.max(all.right,r.right)}:{left:r.left,right:r.right};}
  if(painted(e))add(e.getBoundingClientRect());
  var walker=document.createTreeWalker(e,NodeFilter.SHOW_TEXT|NodeFilter.SHOW_ELEMENT),n;
  while((n=walker.nextNode())){
    if(n.nodeType===3){if(n.data.trim()){range.selectNodeContents(n);Array.prototype.forEach.call(range.getClientRects(),add);}}
    else if(/^(BUTTON|INPUT|SELECT|IMG|SVG)$/i.test(n.tagName))add(n.getBoundingClientRect());
  }
  return all;
}
function moveLead(e,box,target,end){
  var ink=inkOf(e);if(!ink)return;
  var r=e.getBoundingClientRect(),cs=getComputedStyle(e),long=ink.right-r.left>end-target;
  /* A bar too long for the place it should have goes as far as it can. */
  var to=long&&(painted(e)||cs.whiteSpace==="nowrap")?Math.min(target,box.right-(ink.right-r.left)):target;
  if(ink.left>=to-8||to-r.left<8||ink.left-r.left>40||cs.textAlign==="center"||cs.textAlign==="right"||cs.textAlign==="end")return;
  if(Math.abs((ink.left-box.left)-(box.right-ink.right))<12&&r.width-(ink.right-ink.left)>24)return;
  e.style.setProperty("--gx-fit-lead",Math.round(parseFloat(cs.marginLeft)+to-r.left)+"px");
  e.style.setProperty("--gx-fit-lead-width",Math.round(Math.max(end,to+(painted(e)?r.width:0))-to)+"px");
  e.classList.add("gx-fit-lead");mark(e,"lead");report.aligned.push(entry(e));
}
/* An inline label with a line to itself: nothing inline right before or after it. */
function ownLine(e){
  return ["previousSibling","nextSibling"].every(function(way){
    var n=e[way];while(n&&(n.nodeType===8||(n.nodeType===3&&!n.data.trim())))n=n[way];
    return !n||(n.nodeType===1&&!/^(inline|contents)/.test(getComputedStyle(n).display));
  });
}
/* One block of a wide band, top to bottom: what is only words and controls lines up with `text` or with what is drawn. A row, a card and a kit part keep their own layout. */
function alignStack(e,text,plain,depth){
  var cs=getComputedStyle(e),box=e.getBoundingClientRect();
  if(kitOwned(e)||painted(e)||e.matches(".gx-options,.gx-grid,table,pre,p,ul,ol,h1,h2,h3,h4,h5,h6")||box.left>=text.left-8)return;
  if(!/^(block|flow-root|list-item)$/.test(cs.display)&&!(cs.display==="flex"&&cs.flexDirection==="column")&&!(cs.display==="grid"&&columns(e)<2))return;
  var art=drawn(e);if(!art&&!plain)return;
  var target=art?Math.min(text.left,art.left):text.left,end=Math.max(text.right,art?art.right:0);
  Array.prototype.forEach.call(e.children,function(c){
    if(/^(SCRIPT|STYLE|TEMPLATE)$/.test(c.tagName)||c.matches("gx-tabs>.gx-seg"))return;
    var look=getComputedStyle(c);if(look.display==="none"||look.position==="absolute"||look.position==="fixed")return;
    if(c.tagName==="GX-TABS")alignTabs(c,text);
    else if(drawn(c)){if(depth<4)alignStack(c,text,false,depth+1);}
    else if(look.display!=="contents"&&(look.display!=="inline"||ownLine(c)))moveLead(c,box,target,end);
  });
}
/* Every tab is measured, shown for a moment before anything is painted. */
function alignTabs(tabs,text){
  var bar=tabs.querySelector(":scope>.gx-seg"),least=-Infinity;
  var panes=Array.prototype.filter.call(tabs.children,function(c){return c.hasAttribute("data-tab");}),hidden=panes.map(function(p){return p.hidden;});
  if(!panes.length)return;
  panes.forEach(function(p,i){
    panes.forEach(function(q,j){q.hidden=j!==i;});
    var art=drawn(p);least=Math.max(least,art?art.left:text.left);
    alignStack(p,text,true,1);
  });
  panes.forEach(function(p,i){p.hidden=hidden[i];});
  if(bar&&bar.getClientRects().length)moveLead(bar,tabs.getBoundingClientRect(),Math.min(text.left,least),text.right);
}
function alignLeads(){
  Array.prototype.forEach.call(document.querySelectorAll("gx-wide"),function(wide){
    var page=wide.parentElement,cs=getComputedStyle(page),tracks=cs.gridTemplateColumns.split(/\s+/);
    if(kitOwned(wide)||cs.display!=="grid"||tracks.length!==3||!wide.getClientRects().length)return;
    var left=page.getBoundingClientRect().left+parseFloat(cs.borderLeftWidth)+parseFloat(cs.paddingLeft)+parseFloat(tracks[0]),text={left:left,right:left+parseFloat(tracks[1])};
    Array.prototype.forEach.call(wide.children,function(c){if(c.tagName==="GX-TABS")alignTabs(c,text);else alignStack(c,text,false,0);});
  });
}
/* Whatever still reaches past the window's right edge, outside any scroller: what `ghostex visual check` warns about. */
function leftovers(){
  var limit=document.documentElement.clientWidth+1,found=[],all=document.body?document.body.querySelectorAll("*"):[],n=Math.min(all.length,8000);
  for(var i=0;i<n&&found.length<8;i++){
    var e=all[i],r=e.getBoundingClientRect();if(!r.width||(r.right<=limit&&r.left>=-1))continue;
    var p=e.parentElement,inside=false;
    while(p&&p!==document.body){if(scrolls(p)||clips(p)){inside=true;break;}p=p.parentElement;}
    if(inside||found.some(function(f){return f.node.contains(e);}))continue;
    found.push({node:e,element:name(e),text:said(e),right:Math.round(r.right)});
  }
  return found.map(function(f){return{element:f.element,text:f.text,right:f.right};});
}
function fit(){
  if(running||!document.body||document.readyState==="loading")return;running=true;
  try{
    undo();report.stacked=[];report.widened=[];report.nowrap=[];report.scroll=[];report.aligned=[];
    lastWidth=document.documentElement.clientWidth;report.width=lastWidth;report.autoColumn=isAutoColumn();
    keepChipsWhole(document.body,false);widenColumns();stackGrids();contain();safeCentres();alignLeads();
    report.overflow=leftovers();
  }finally{running=false;}
}
function later(){if(queued)return;queued=requestAnimationFrame(function(){queued=0;fit();});}
addEventListener("resize",function(){if(document.documentElement.clientWidth!==lastWidth)later();});
addEventListener("load",later);
if(document.fonts&&document.fonts.ready)document.fonts.ready.then(later);
if(document.readyState==="loading")document.addEventListener("DOMContentLoaded",fit);else fit();
})();</script>"##;

#[cfg(test)]
mod tests {
    use super::super::builtin::{current_block, with_current_block, BUILTIN_END, BUILTIN_START};
    use super::super::kit::KIT_SCRIPT;
    use super::super::prepare::PAGE_CONTENT_SECURITY_POLICY;
    use super::*;

    #[test]
    fn the_built_in_block_ends_with_the_fit_after_the_kit() {
        let block = current_block();
        let kit = block.find(KIT_SCRIPT).expect("the kit's script");
        let style = block.find(FIT_STYLE).expect("the fit's style");
        let script = block.find(FIT_SCRIPT).expect("the fit's script");
        assert!(kit < style && style < script);
        assert!(block.ends_with(&format!("{FIT_SCRIPT}{BUILTIN_END}")));
    }

    /// builtin.rs finds each built-in part's end at its first `</style>` or `</script>`.
    #[test]
    fn each_part_closes_only_at_its_end() {
        assert_eq!(FIT_STYLE.matches("</style>").count(), 1);
        assert!(FIT_STYLE.ends_with("</style>"));
        assert_eq!(FIT_SCRIPT.matches("</script>").count(), 1);
        assert!(FIT_SCRIPT.ends_with("</script>"));
        assert!(!FIT_SCRIPT.contains("<!--"));
    }

    #[test]
    fn a_page_published_before_the_fit_gets_it_when_served() {
        let page = format!(
            "<!doctype html><html><head>{BUILTIN_START}<style>old</style>{BUILTIN_END}<title>t</title></head><body></body></html>"
        );
        let served = with_current_block(page, PAGE_CONTENT_SECURITY_POLICY);
        assert!(served.contains(FIT_STYLE) && served.contains(FIT_SCRIPT));
        assert!(!served.contains("<style>old</style>"));
    }

    #[test]
    fn a_narrow_screen_gets_the_phone_gutter_and_no_sideways_page() {
        let narrow = &FIT_STYLE[FIT_STYLE
            .find("@media (max-width:600px)")
            .expect("the phone rules")..];
        assert!(narrow.contains("--gx-gutter:16px"));
        assert!(narrow.contains("html{overflow-x:clip}"));
        assert!(FIT_STYLE.contains("text-size-adjust:100%"));
    }
}
