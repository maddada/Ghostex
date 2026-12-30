/* "Clear picks": takes picks off the page, so the reader sends only their own words or their own picks.
   CDXC:LivePages 2026-12-30 DECISION: User: "sometimes I don't want the recommended answers at all anywhere. I want to just go to the bottom and write an essay about what I want", then on the page "Live pages: deselect the recommended answers" (Q3709), instead of a row in the ⋯ menu ("we already have too many options there"): "below the "Anything else" text box ... it says "Clear picks". When I click on "Clear picks", it should show two buttons appear there to the right of this: "Everything", "Suggested"", and "when I click on "3 suggested", whatever, I will need to see "Clear Everything" or "Suggested", because sometimes I want to keep my own picks". So the same two stand under the box and in the list the bar's count opens (kit/question_list.js).
   Everything takes every pick off. Suggested takes off only what the page picked and the reader never touched. Words the reader typed, menus (they always have a value) and cards that went on their own stay. Undo gives a question its pick back unless it has a new one.
   `host` is what setup.js lends: `questions`, `open(q)` whether its picks can change now, `closed()` a page that takes no answers any more, `mine(q,on)` whether an answer is the reader's own, `taken()` a copy of whose answers the owner took from a shared page, by question key, `retake(records)` puts some of those back, `changed()` brings the page's other parts up to date. */
function clearPicks(host){
  var lines=[],toast=null;
  function picked(q){return q.choices.some(function(c){return c.on();});}
  function found(all){return host.questions.filter(function(q){return picked(q)&&host.open(q)&&(all||!host.mine(q));});}
  function own(q){var a={};q.collect(a);return a;}
  function put(q,pick){var a=own(q);a[q.key]=pick;q.restore(a);}
  function drop(){if(!toast)return;clearTimeout(toast.timer);toast.node.remove();toast=null;}
  function clear(all){
    var kept=host.taken(),was=found(all).map(function(q){var a=own(q);return{q:q,pick:a[q.key],all:JSON.stringify(a),mine:host.mine(q),from:kept[q.key]};});if(!was.length)return;
    was.forEach(function(w){put(w.q,SKIPPED);});host.changed();
    say(was.length===1?"1 pick cleared":was.length+" picks cleared",function(){
      drop();
      var from={},back=was.filter(function(w){return host.open(w.q)&&!picked(w.q);});
      /* A note written since is the reader's own work, so that answer stays theirs. */
      back.forEach(function(w){put(w.q,w.pick);host.mine(w.q,w.mine||JSON.stringify(own(w.q))!==w.all);if(w.from)from[w.q.key]=w.from;});
      host.retake(from);
      host.changed();
    });
  }
  function say(text,undo){
    drop();var old=document.getElementById("gx-used"),node=el("div"),b=el("button","gx-from-back","Undo");if(old)old.remove();
    node.id="gx-used";node.setAttribute("role","status");b.type="button";b.addEventListener("click",undo);node.append(el("span",null,text),b);
    document.body.append(node);toast={node:node,timer:setTimeout(drop,9000)};
  }
  /* The two buttons. `after` runs once one of them was pressed. */
  function pair(after){
    var both=el("span","gx-clear-both");
    [["Everything",true],["Suggested",false]].forEach(function(k){
      var b=el("button","gx-clear-go",k[0]);b.type="button";b.setAttribute("aria-label","Clear "+k[0].toLowerCase());
      b.addEventListener("click",function(){clear(k[1]);after();});both.append(b);lines.push({b:b,all:k[1]});
    });
    return both;
  }
  /* Under "Anything else?": the two appear to the right of the words on a click. */
  function under(){
    var line=el("div","gx-clear"),words=el("button","gx-clear-words","Clear picks"),both=pair(function(){show(false);words.focus({preventScroll:true});});
    function show(on){both.hidden=!on;words.setAttribute("aria-expanded",on?"true":"false");}
    words.type="button";words.addEventListener("click",function(){show(both.hidden);});show(false);
    line.addEventListener("keydown",function(e){if(e.key==="Escape"&&!both.hidden){e.preventDefault();e.stopPropagation();show(false);words.focus({preventScroll:true});}});
    line.append(words,both);lines.push({line:line,b:words,all:true,shut:function(){show(false);}});return line;
  }
  /* The last line of the list of questions. */
  function foot(after){var line=el("div","gx-clear gx-clear-foot");line.append(el("span","gx-clear-label","Clear"),pair(after));lines.push({line:line});return line;}
  function sync(){
    var closed=host.closed(),some=found(true).length>0,suggested=found(false).length>0;if(closed)drop();
    lines.forEach(function(l){
      if(l.line&&l.line.hidden!==closed)l.line.hidden=closed;
      if(l.b){var off=!(l.all?some:suggested);if(l.b.disabled!==off)l.b.disabled=off;if(off&&l.shut)l.shut();}
    });
  }
  return{under:under,foot:foot,sync:sync,any:host.questions.some(function(q){return q.choices.length>0;})};
}
