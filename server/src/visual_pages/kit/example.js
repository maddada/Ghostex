/* CDXC:SessionChat 2026-12-15 DECISION:
   User approved "Live pages: the final result" (Q1611, all four): a page's own script reads the reader's picks and hears every change (`ghostex.picks`), including when a saved draft comes back, so a working example follows the decision without watching the kit's buttons; and a `<gx-example screens="A, B">` gets a Screens row and a Restart button, the only thing that starts the example over (`ghostex.example`). `ghostex visual check --screens` opens each named screen through `ghostex.example.show` and checks it like the page. */
var PICKS={source:null,listeners:[],last:{}};
/* The answer a question has now, by its name, title or tag: the picked value (a list for a pick-any question, the typed text for a text one, an object for menus), or null when nothing is picked. */
function pickValue(name){
  var s=PICKS.source;if(!s)return undefined;
  var q=s.find(name);if(!q)return undefined;
  var out={};q.collect(out);var v=out[q.key];
  if(v===SKIPPED||v===undefined)return q.multiple?[]:null;
  return v;
}
function emitPicks(){
  var s=PICKS.source;if(!s)return;
  PICKS.listeners.forEach(function(l){
    var q=l.name==="*"?null:s.find(l.name);
    var names=l.name==="*"?s.all().map(function(x){return x.key;}):q?[q.key]:[];
    names.forEach(function(key){
      var v=pickValue(key),json=JSON.stringify(v);
      if(l.seen[key]===json)return;l.seen[key]=json;
      try{l.fn(v,key);}catch(e){if(window.console)console.error(e);}
    });
  });
}
function examplesOf(){return Array.prototype.slice.call(document.querySelectorAll("gx-example"));}
var EXAMPLE={screenFns:[],restartFns:[],current:null};
function screensOf(ex){return (ex.getAttribute("screens")||"").split(",").map(function(s){return s.trim();}).filter(Boolean);}
function allScreens(){var out=[];examplesOf().forEach(function(ex){screensOf(ex).forEach(function(s){if(out.indexOf(s)<0)out.push(s);});});return out;}
function markScreen(name){EXAMPLE.current=name;examplesOf().forEach(function(ex){Array.prototype.forEach.call(ex.querySelectorAll(":scope>.gx-example-bar .gx-seg>button"),function(b){b.setAttribute("aria-pressed",b.textContent===name?"true":"false");});});}
function showScreen(name,ex){markScreen(name);EXAMPLE.screenFns.forEach(function(fn){try{fn(name,ex||examplesOf()[0]||null);}catch(e){if(window.console)console.error(e);}});}
function restartExample(ex){markScreen(null);EXAMPLE.restartFns.forEach(function(fn){try{fn(ex||examplesOf()[0]||null);}catch(e){if(window.console)console.error(e);}});}
if(window.ghostex){
  ghostex.picks={
    get:function(name){var v=pickValue(String(name));return v===undefined?null:v;},
    /* Calls `fn(value, name)` now (once the kit has drawn the questions) and on every change; "*" hears every question. */
    on:function(name,fn){if(typeof fn!=="function")return;var l={name:String(name),fn:fn,seen:{}};PICKS.listeners.push(l);if(PICKS.source)emitPicks();return function(){var i=PICKS.listeners.indexOf(l);if(i>=0)PICKS.listeners.splice(i,1);};}
  };
  ghostex.example={
    get screens(){return allScreens();},
    get current(){return EXAMPLE.current;},
    onScreen:function(fn){if(typeof fn==="function"){EXAMPLE.screenFns.push(fn);drawBarsSoon();}},
    onRestart:function(fn){if(typeof fn==="function"){EXAMPLE.restartFns.push(fn);drawBarsSoon();}},
    /* Opens a named screen as the Screens row would; `ghostex visual check --screens` calls it. */
    show:function(name){showScreen(String(name));return EXAMPLE.screenFns.length>0;},
    /* The example's own script says which screen it is on now, so the Screens row follows it. */
    at:function(name){markScreen(name==null?null:String(name));},
    restart:function(){restartExample();}
  };
}
/* CDXC:LivePages 2026-12-30 DECISION: User, of a drawing that only shows something: "i saw this restart button bunch of places of this live page even tho nothing to restart there". So the bar under a `<gx-example>` holds only what the page's script answers: the named screens once it has `onScreen`, Restart once it has `onRestart`, and without either there is no bar. */
/* With several examples on a page, Restart stands under those the reader can use: one with nothing to press or type in is a drawing beside a working one. When none can be told apart, all keep it. */
function usable(ex){
  if(screensOf(ex).length)return true;
  return Array.prototype.some.call(ex.querySelectorAll("*"),function(e){
    /* The kit's own bar says nothing about the example above it. */
    if(e.closest(".gx-example-bar"))return false;
    return e.matches("button,input,select,textarea,summary,canvas,iframe,[contenteditable],[tabindex],[role=button],[onclick]")||!e.closest("a")&&getComputedStyle(e).cursor==="pointer";
  });
}
function drawBars(){
  var all=examplesOf(),used=EXAMPLE.restartFns.length?all.length>1?all.filter(usable):all:[];
  if(EXAMPLE.restartFns.length&&!used.length)used=all;
  all.forEach(function(ex){
    var bar=ex.querySelector(":scope>.gx-example-bar"),names=EXAMPLE.screenFns.length?screensOf(ex):[],again=used.indexOf(ex)>=0;
    if(!bar){if(!names.length&&!again)return;bar=el("div","gx-example-bar");ex.append(bar);}
    if(names.length&&!bar.querySelector(":scope>.gx-seg")){
      var seg=el("span","gx-seg");seg.setAttribute("role","group");seg.setAttribute("aria-label","Screens");
      names.forEach(function(n){var b=el("button",null,n);b.type="button";b.setAttribute("aria-pressed",n===EXAMPLE.current?"true":"false");b.addEventListener("click",function(){showScreen(n,ex);});seg.append(b);});
      bar.prepend(el("span","gx-example-label","Screens"),seg);
    }
    var restart=bar.querySelector(":scope>.gx-example-restart");
    if(!again&&restart){restart.remove();if(!bar.firstChild)bar.remove();}
    if(again&&!restart){
      restart=el("button","gx-button gx-example-restart","Restart");restart.type="button";restart.addEventListener("click",function(){restartExample(ex);});
      bar.append(restart);
    }
  });
}
/* A page's script draws its example when it hears the picks, when the document is ready or later, and what can be used in it is there only then: so the bars wait for the script's turn to end, and are looked at once more when all is loaded. */
var barsReady=false,barsTimer=0;
function drawBarsSoon(){if(!barsReady)return;clearTimeout(barsTimer);barsTimer=setTimeout(drawBars,0);}
function setupExamples(){barsReady=true;drawBarsSoon();addEventListener("load",drawBarsSoon);}
