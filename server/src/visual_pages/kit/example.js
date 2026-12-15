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
    onScreen:function(fn){if(typeof fn==="function")EXAMPLE.screenFns.push(fn);},
    onRestart:function(fn){if(typeof fn==="function")EXAMPLE.restartFns.push(fn);},
    /* Opens a named screen as the Screens row would; `ghostex visual check --screens` calls it. */
    show:function(name){showScreen(String(name));return EXAMPLE.screenFns.length>0;},
    /* The example's own script says which screen it is on now, so the Screens row follows it. */
    at:function(name){markScreen(name==null?null:String(name));},
    restart:function(){restartExample();}
  };
}
/* A `<gx-example screens="Replying, Waiting to switch">` holding a working example: the kit adds a bar under it with the named screens and Restart. */
function setupExamples(){
  examplesOf().forEach(function(ex){
    if(ex.querySelector(":scope>.gx-example-bar"))return;
    var bar=el("div","gx-example-bar"),names=screensOf(ex);
    if(names.length){
      bar.append(el("span","gx-example-label","Screens"));
      var seg=el("span","gx-seg");seg.setAttribute("role","group");seg.setAttribute("aria-label","Screens");
      names.forEach(function(n){var b=el("button",null,n);b.type="button";b.setAttribute("aria-pressed","false");b.addEventListener("click",function(){showScreen(n,ex);});seg.append(b);});
      bar.append(seg);
    }
    var restart=el("button","gx-button gx-example-restart","Restart");restart.type="button";restart.addEventListener("click",function(){restartExample(ex);});
    bar.append(restart);ex.append(bar);
  });
}
