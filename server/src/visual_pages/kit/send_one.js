/* "Send this one": on a page with 5 or more questions, one card goes to the agent on its own and folds to a line that says how it is going; the rest of the page stays open. The user's decisions and the rules are on server/src/visual_pages/cards.rs, which keeps what was sent (`ghostex.sentCards`, by question key) and answers the page's `/card`.
   `host` is what setup.js lends: `busy()` says why nothing can go yet (or ""), `redraw()` brings the page's other parts up to date (options, boxes, the count, the main button), `save()` keeps the draft, `keep()` does it at once and says whether it landed, and `done(answers)` closes a page whose last card went out. Returns null on a page that has no single cards. */
var ONE_MIN=5,ONE_STATES={held:"Sent",sent:"Sent",working:"Working",finished:"Finished",left:"Left open",failed:"Not sent yet"};
function sendOne(questions,host){
  var api=window.ghostex;
  if(!api||api.exported||api.shared)return null;
  var cards=api.sentCards||{};
  if(!Object.keys(cards).length&&(questions.length<ONE_MIN||window.__gxReadOnly||api.answered||api.withdrawn))return null;
  /* `reopened`: sent cards the reader opened for a change, kept in the draft. `until`: when a held card goes, on this device's clock. `asked` counts the presses, so an answer to an older look never undoes what a press just did. */
  var reopened={},until={},locked={},closed=false,previewing=false,asked=0,looking=false,timer=0,ticker=0,wait=0,queue=Promise.resolve(),units=[],folds=[];
  questions.forEach(function(q){
    /* Questions with the same `together="<word>"` go in one press. */
    var word=(q.el.getAttribute("together")||"").trim(),unit=word&&units.filter(function(u){return u.word===word;})[0];
    if(!unit){unit={word:word,qs:[],busy:false,error:""};units.push(unit);}
    unit.qs.push(q);q.unit=unit;
  });
  questions.forEach(function(q){
    /* The whole card folds when everything asked in it goes in one press, else only the question. */
    var card=q.el.closest(".gx-card"),node=card&&questions.every(function(o){return o.unit===q.unit||!card.contains(o.el);})?card:q.el;
    var fold=folds.filter(function(f){return f.node===node;})[0];
    if(!fold){fold={node:node,qs:[],unit:q.unit,open:false,line:null,foot:null};folds.push(fold);}
    fold.qs.push(q);
  });
  function own(q){var out={};q.collect(out);return out;}
  function flat(v){return v&&typeof v==="object"&&!Array.isArray(v)?"{"+Object.keys(v).sort().map(function(k){return JSON.stringify(k)+":"+flat(v[k]);}).join()+"}":JSON.stringify(v);}
  /* A pick, words, or only a note on one of its rows. */
  function has(q){return q.el.classList.contains("gx-has-answer")||Object.keys(own(q)).some(function(k){return k!==q.key;});}
  function isSent(q){return !!cards[q.key]&&!reopened[q.key];}
  function edited(q){return !!reopened[q.key]&&!!cards[q.key]&&flat(own(q))!==flat(cards[q.key].answers);}
  function sentCount(){return questions.filter(function(q){return !!cards[q.key];}).length;}
  function button(cls,text,press){var b=el("button","gx-one-b"+(cls?" "+cls:""),text);b.type="button";b.addEventListener("click",press);return b;}
  function plain(text){var out="",at=0;refs(text).forEach(function(r){out+=text.slice(at,r.start)+r.label;at=r.end;});return out+text.slice(at);}
  /* A card's answer in words: the picks as the page names them, "with your note" when both, or the note itself. */
  function words(fold){
    return fold.qs.map(function(q){
      var given=(cards[q.key]||{}).answers||{},v=given[q.key],picks=v==null||v===SKIPPED?[]:Array.isArray(v)?v:typeof v==="object"?Object.keys(v).map(function(name){
        var menu=q.el.querySelector('select[name="'+CSS.escape(name)+'"]'),o=menu&&Array.prototype.filter.call(menu.options,function(o){return o.value===v[name];})[0];return o?o.textContent.trim():v[name];}):[v];
      picks=picks.filter(function(p){return !!p&&!isOther(p);}).map(function(p){var c=q.choices.filter(function(c){return c.value===p;})[0];return c?c.label:plain(String(p));});
      var notes=Object.keys(given).filter(function(k){return k!==q.key;}).map(function(k){return plain(String(given[k]));});
      return picks.length?picks.join(", ")+(notes.length?", with your note":""):notes.join(" ");
    }).filter(Boolean).join(" \u00b7 ");
  }
  function titleOf(fold){
    var h=fold.node!==fold.qs[0].el&&Array.prototype.filter.call(fold.node.querySelectorAll("h2,h3,h4,h5"),function(h){return !h.closest("gx-question,details");})[0];
    if(h){h=h.cloneNode(true);Array.prototype.forEach.call(h.querySelectorAll("button"),function(b){b.remove();});}
    return h&&h.textContent.replace(/\s+/g," ").trim()||questionText(fold.qs[0]);
  }
  function questionText(q){return q.el.querySelector(".gx-q-title").textContent.replace(/\s+/g," ").trim();}
  /* A fold of several questions says how the one furthest behind is doing. */
  function cardOf(fold){
    var order=["failed","held","sent","working","left","finished"],found=fold.qs.map(function(q){return cards[q.key];}).filter(Boolean);
    return found.sort(function(a,b){return order.indexOf(a.state)-order.indexOf(b.state);})[0]||null;
  }
  function link(url,text){var a=el("a",null,text);a.href=url;a.target="_blank";a.rel="noopener";return a;}
  function secondsLeft(fold){var at=Math.max.apply(null,fold.qs.map(function(q){return until[q.key]||0;}));return at?Math.ceil((at-Date.now())/1000):null;}
  function drawLine(fold,card){
    var line=fold.line,state=card.state,left=state==="held"?secondsLeft(fold):null;
    if(state==="held"&&left!=null&&left<=0)state="sent";
    var sig=JSON.stringify([state,card.answers,card.thread,card.link,card.text,card.failure,fold.open,closed,fold.unit.busy,fold.unit.error]);
    if(!line){line=fold.line=el("div","gx-one-line");fold.node.insertBefore(line,fold.node.firstChild);}
    if(line.__gxSig===sig)return;
    line.__gxSig=sig;line.textContent="";
    var what=el("button","gx-one-what"),side=el("div","gx-one-side"),shown=el("span","gx-one-state gx-one-"+state,ONE_STATES[state]||ONE_STATES.sent);
    what.type="button";what.setAttribute("aria-expanded",fold.open?"true":"false");
    if(fold.open)what.append(el("span",null,"Hide the card"));
    else{what.setAttribute("data-gx-tip","Show the card");what.append(el("b",null,titleOf(fold)),el("span",null,words(fold)));}
    what.addEventListener("click",function(){fold.open=!fold.open;draw();fold.line.querySelector(".gx-one-what").focus({preventScroll:true});});
    side.append(shown);shown.setAttribute("role","status");
    if(state==="working"&&card.thread)side.append(link(card.thread.url,card.thread.title||"Open the thread"));
    if(state==="finished"||state==="left"){
      if(card.link)side.append(link(card.link,card.text||"See the result"));
      else if(card.text)side.append(el("span",null,card.text));
      else if(card.thread&&state==="finished")side.append(link(card.thread.url,card.thread.title||"Open the thread"));
    }
    var act=null;
    if(state==="held"&&!closed){act=button("gx-one-go","Unsend",function(){unsend(fold);});act.setAttribute("aria-label","Unsend");act.append(el("small",null,left==null?"":left+" s"));}
    else if(state==="failed")act=button("gx-one-go","Send again",function(){again(fold,card);});
    else if(!closed&&(state==="sent"||state==="working"||state==="left"))act=button("","Change",function(){reopen(fold);});
    if(act){act.classList.add("gx-one-act");act.disabled=fold.unit.busy;side.append(act);}
    line.append(what,side);
    var said=fold.unit.error||(state==="failed"&&card.failure?card.failure+" It is saved here.":"");
    if(said)line.append(el("p",state==="failed"?"gx-one-error":null,said));
  }
  function drawFoot(fold){
    var unit=fold.unit,change=fold.qs.some(function(q){return !!reopened[q.key];}),whole=unit.qs.length===questions.length||questions.length<ONE_MIN;
    var ready=unit.qs.every(has)&&(!change||unit.qs.some(edited)),show=!closed&&!previewing&&(change||!whole);
    var foot=fold.foot;
    if(!foot){if(!show)return;foot=fold.foot=el("div","gx-one-foot");fold.qs[fold.qs.length-1].el.append(foot);}
    foot.hidden=!show;
    /* A press sends the whole group, so say which of it still needs an answer once this one has its own. */
    var blank=!change&&fold.qs.every(has)?unit.qs.filter(function(q){return !has(q);})[0]:null;
    var sig=JSON.stringify([change,unit.busy,unit.error,!!blank&&blank.key]);
    if(foot.__gxSig!==sig){
      foot.__gxSig=sig;foot.textContent="";
      var n=unit.qs.length,said=unit.error||(unit.busy?"Sending\u2026":change?"Already sent. The agent will be told what changed.":blank?"These go together. Answer \u201c"+questionText(blank)+"\u201d too.":"");
      if(said){var say=el("span",unit.error?"gx-one-said gx-one-error":"gx-one-said",said);say.setAttribute("role","status");foot.append(say);}
      if(change)foot.append(button("",n>1?"Keep both as sent":"Keep as sent",function(){keep(fold);}));
      var go=button("gx-one-go",change?"Send the change":n===1?"Send this one":n===2?"Send both":"Send all "+n,function(){press(fold,change?"change":"send");});
      if(!change)go.setAttribute("data-gx-tip",n===1?"Sends only this card. The rest stays open.":"These go together. The rest stays open.");
      go.classList.add("gx-one-act");foot.append(go);
      if(change&&n>2)foot.querySelector(".gx-one-b").textContent="Keep all as sent";
    }
    Array.prototype.forEach.call(foot.querySelectorAll("button"),function(b){b.disabled=unit.busy||b.classList.contains("gx-one-act")&&!ready;});
  }
  function draw(){
    folds.forEach(function(fold){
      var card=cardOf(fold),folded=!previewing&&!!card&&fold.qs.every(isSent);
      if(folded){drawLine(fold,card);if(fold.foot)fold.foot.hidden=true;}else{fold.open=false;drawFoot(fold);}
      if(fold.line)fold.line.hidden=!folded;
      fold.node.classList.toggle("gx-one-sent",folded);fold.node.classList.toggle("gx-one-folded",folded&&!fold.open);
    });
    var held=!closed&&Object.keys(cards).some(function(k){return cards[k].state==="held";});
    if(held&&!ticker)ticker=setInterval(tick,250);else if(!held&&ticker){clearInterval(ticker);ticker=0;}
  }
  function tick(){
    folds.forEach(function(fold){
      var card=cardOf(fold),s=card&&card.state==="held"&&fold.line&&fold.line.querySelector(".gx-one-act small"),left=s?secondsLeft(fold):null;
      if(left==null)return;
      if(left<=0)drawLine(fold,card);else if(s.textContent!==left+" s")s.textContent=left+" s";
    });
  }
  /* Brings each question in line with whether it is sent: a sent one shows what went and takes no more input. */
  function settle(again){
    questions.forEach(function(q){
      var sent=isSent(q);
      if(sent&&(again||locked[q.key]!==flat(cards[q.key].answers))){q.unlock();q.restore(cards[q.key].answers);q.lock();locked[q.key]=flat(cards[q.key].answers);}
      else if(!sent&&locked[q.key]){delete locked[q.key];if(!closed)q.unlock();}
    });
    host.redraw();draw();
  }
  /* The cards as Ghostex has them now. The first press counts: a card another device sent folds here too, whatever was picked on it. */
  function take(next){
    next=next||{};
    if(flat(next)!==flat(cards))wait=0;
    Object.keys(next).forEach(function(k){if(typeof next[k].leftMs==="number")until[k]=Date.now()+next[k].leftMs;else delete until[k];});
    Object.keys(reopened).forEach(function(k){if(!next[k])delete reopened[k];});
    cards=next;
    /* Someone else's answers are on show: the reader's own come back with `start` when that ends. */
    if(previewing)return;
    settle(false);plan();
  }
  function plan(){
    clearTimeout(timer);timer=0;
    if(document.visibilityState==="hidden")return;
    var next=0;
    Object.keys(cards).forEach(function(k){
      var s=cards[k].state,ms=s==="held"?(until[k]?until[k]-Date.now()+600:1):s==="sent"||s==="working"?Math.min(30000,wait||4000):0;
      if(ms)next=next?Math.min(next,Math.max(300,ms)):Math.max(300,ms);
    });
    if(next)timer=setTimeout(look,next);
  }
  function look(){
    clearTimeout(timer);timer=0;if(looking||previewing)return;
    looking=true;var at=asked;wait=Math.min(30000,(wait||4000)*1.4);
    api.__cards().then(function(j){
      looking=false;
      if(j&&at===asked&&!units.some(function(u){return u.busy;})){
        take(j.sentCards);
        if(j.answered&&!closed&&!previewing&&questions.every(function(q){return !!cards[q.key];})){var all={};questions.forEach(function(q){Object.assign(all,cards[q.key].answers);});host.done(all);}
      }
      plan();
    });
  }
  function keepReopened(){var keys=Object.keys(reopened);api.__saveDraft("reopened",keys.length?keys:null);}
  /* One press after the other: each answer holds all cards as they were at that moment, so an older one arriving last would open a card that was sent. */
  function ask(unit,body){
    asked++;unit.busy=true;unit.error="";draw();
    var turn=queue.then(function(){return api.__card(body);});queue=turn.catch(function(){});
    return turn.then(function(j){asked++;unit.busy=false;return j.cards||{};},function(e){
      asked++;unit.busy=false;unit.error=e&&e.message||"Not sent. Try again.";if(e&&e.cards)take(e.cards);else draw();throw e;});
  }
  /* A card folds from its bottom button up, so its line can end above the window: bring it back in sight. */
  function inSight(fold){
    var act=fold.line&&!fold.line.hidden?fold.line.querySelector(".gx-one-act"):fold.foot&&fold.foot.querySelector(".gx-one-act"),r=fold.node.getBoundingClientRect(),top=64;
    if(act&&!act.disabled)act.focus({preventScroll:true});
    if(r.top<top||r.top>innerHeight-80)(document.scrollingElement||document.documentElement).scrollBy(0,r.top-top);
  }
  function press(fold,op){
    var why=host.busy(),unit=fold.unit,given={};
    if(why){unit.error=why;draw();return;}
    /* The page's last card answers the page, so words in "Anything else?" must be with Ghostex before it goes: they wait for Submit then. */
    if(questions.every(function(q){return !!cards[q.key]||q.unit===unit;})&&!host.keep()){unit.error="Your notes aren't saved yet. Try again in a moment.";draw();return;}
    unit.qs.forEach(function(q){given[q.key]=own(q);});
    ask(unit,{op:op,cards:given}).then(function(next){
      unit.qs.forEach(function(q){delete reopened[q.key];});keepReopened();host.save();take(next);inSight(fold);
    },function(){});
  }
  function unsend(fold){
    var unit=fold.unit;
    ask(unit,{op:"unsend",keys:unit.qs.map(function(q){return q.key;})}).then(function(next){
      /* An unsent change is open again as it was typed; the agent still has the earlier one. */
      unit.qs.forEach(function(q){if(next[q.key])reopened[q.key]=true;});keepReopened();take(next);inSight(fold);
    },function(){});
  }
  function again(fold,card){
    var unit=fold.unit;unit.busy=true;unit.error="";draw();
    api.retryDelivery(card.delivery).then(function(){unit.busy=false;asked++;look();draw();},function(e){unit.busy=false;unit.error=e&&e.message||"Not sent. Try again.";draw();});
  }
  function reopen(fold){fold.unit.error="";fold.unit.qs.forEach(function(q){reopened[q.key]=true;});keepReopened();settle(false);inSight(fold);}
  function keep(fold){fold.unit.error="";fold.unit.qs.forEach(function(q){delete reopened[q.key];});keepReopened();settle(true);host.save();inSight(fold);}
  /* The page's own refresh may be older than the last press, so it only says that it is worth a look. */
  function states(all){return flat(Object.keys(all||{}).sort().map(function(k){var c=all[k];return[k,c.state,c.atMs,c.link,c.text,c.thread&&c.thread.url];}));}
  document.addEventListener("gx-page-meta",function(){if(api.sentCards!==undefined&&states(api.sentCards)!==states(cards))look();});
  document.addEventListener("visibilitychange",function(){if(document.visibilityState!=="hidden"&&Object.keys(cards).length){wait=0;look();}});
  return{
    isSent:isSent,
    /* How many questions are still open once some were sent, else null. */
    left:function(){var n=sentCount();return n?questions.length-n:null;},
    count:function(){var n=sentCount(),N=questions.length;return n?{long:n===N||closed?"All "+N+" sent":n+" sent \u00b7 "+(N-n)+" left",short:(closed?N:n)+"/"+N,all:n===N||closed}:null;},
    /* Follows a pick or a note on an open card. */
    sync:function(){units.forEach(function(u){if(!u.busy)u.error="";});draw();},
    /* The page's answers were just put in place (the page opened, a newer draft came, a preview ended): sent cards go back to what went. */
    start:function(){
      var kept=api.__draft("reopened");reopened={};
      if(!closed&&Array.isArray(kept))kept.forEach(function(k){if(cards[k])reopened[k]=true;});
      settle(true);if(Object.keys(cards).length)look();
    },
    preview:function(on){previewing=on;draw();if(!on)plan();},
    /* Submit sends what is left. A card open for a change goes first, or its edit would be lost: the rest leaves it out. */
    changes:function(){
      var given={},some=false,blank=units.filter(function(u){return u.qs.some(edited)&&!u.qs.every(has);})[0];
      if(blank)return function(){
        var q=blank.qs.filter(function(q){return !has(q);})[0],fold=folds.filter(function(f){return f.qs.indexOf(q)>=0;})[0];inSight(fold);
        return Promise.reject(new Error("You changed a card you already sent, but \u201c"+questionText(q)+"\u201d has no answer. Answer it, or keep the card as sent."));
      };
      units.forEach(function(u){if(u.qs.some(edited)&&u.qs.every(has))u.qs.forEach(function(q){given[q.key]=own(q);some=true;});});
      return some?function(){return ask({},{op:"change",cards:given}).then(function(next){reopened={};keepReopened();take(next);});}:null;
    },
    /* The page is answered or takes no answers: no more Unsend or Change, and the lines still follow the work. */
    close:function(){closed=true;reopened={};settle(true);plan();}
  };
}
