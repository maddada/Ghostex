/* "Send this one", on every card that asks something: that card goes to the agent on its own and folds to a line that says how it is going; the rest of the page stays open. Where one press takes every question of the page, it is the page's own Send (`host.send()`). The user's decisions and the rules are on server/src/visual_pages/cards.rs, which keeps what was sent (`ghostex.sentCards`, by question key) and answers the page's `/card`.
   A press shows at once (the user's decision on kit/steady.js): the card folds on the click and Ghostex hears of it right after. `known` is what Ghostex said last, `going` the presses it has not answered yet, and `cards` the two together, which is all the page shows. A press that fails is taken back out: the card opens again with its answer and says why.
   `host` is what setup.js lends: `busy()` says why nothing can go yet (or ""), `redraw()` brings the page's other parts up to date (options, boxes, the count, the main button), `save()` keeps the draft, `saved()` promises whether it is with Ghostex, `say(text)` tells the reader what they can't see from here, `place` holds their place (kit/steady.js), and `done(answers)` closes a page whose last card went out. Returns null on a page that has no single cards.
   ONE_MIN: a computer with an older Ghostex takes single cards only from pages with this many questions, and says nothing of `anyCard`. */
/* ONE_HOLD: how long Ghostex holds a card for Unsend (Settings > Chat, `unsendMs` of /draft), for the countdown until it says so itself. */
var ONE_MIN=5,ONE_HOLD=5000,holdKnown=false,ONE_STATES={held:"Sent",sending:"Sending\u2026",sent:"Sent",working:"Working",finished:"Finished",left:"Left open",failed:"Not sent yet"};
function sendOne(questions,host){
  var api=window.ghostex;
  if(!api||api.exported||api.shared)return null;
  var known=api.sentCards||{},cards=known,going=[],earlier={},place=host.place;
  var few=questions.length<ONE_MIN&&!api.anyCard;
  if(!questions.length||!Object.keys(cards).length&&(few||window.__gxReadOnly||api.answered||api.withdrawn||api.takenBack&&api.takenBack.reached))return null;
  /* `reopened`: sent cards the reader opened for a change, kept in the draft. `until`: when a held card goes, on this device's clock. `told`: the same as Ghostex put it, to notice when a card sent on another device starts the wait again. `asked` counts the presses, so an answer to an older look never undoes what a press just did. */
  var reopened={},until={},told={},locked={},closed=false,previewing=false,asked=0,pressedAt=-1000,looking=false,timer=0,ticker=0,wait=0,queue=Promise.resolve(),units=[],folds=[];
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
    if(!fold){fold={node:node,qs:[],unit:q.unit,open:false,line:null,foot:null,look:"open",late:null,rest:function(){var run=fold.late;fold.late=null;if(run)run();}};folds.push(fold);}
    fold.qs.push(q);
  });
  folds.forEach(place.add);
  /* "Live page" beside it (kit/card_page.js); null where there is none. */
  var pages=cardPages({titleOf:titleOf,own:own,draw:function(){place.keep(draw);},fold:foldAsked,look:function(){wait=0;look();}});
  function own(q){var out={};q.collect(out);return out;}
  function flat(v){return v&&typeof v==="object"&&!Array.isArray(v)?"{"+Object.keys(v).sort().map(function(k){return JSON.stringify(k)+":"+flat(v[k]);}).join()+"}":JSON.stringify(v);}
  /* A pick, words, or only a note on one of its rows. */
  function has(q){return q.el.classList.contains("gx-has-answer")||Object.keys(own(q)).some(function(k){return k!==q.key;});}
  function isAsked(fold){return !!pages&&!previewing&&!closed&&!!pages.at(fold)&&!fold.qs.some(function(q){return !!cards[q.key];});}
  function foldsOf(unit){return folds.filter(function(f){return f.unit===unit;});}
  function isSent(q){return !!cards[q.key]&&!reopened[q.key];}
  function edited(q){return !!reopened[q.key]&&!!cards[q.key]&&flat(own(q))!==flat(cards[q.key].answers);}
  function sentCount(){return questions.filter(function(q){return !!cards[q.key];}).length;}
  /* The keyboard follows a pressed card to its next button, so a key held down must not press that one too. */
  function button(cls,text,press){var b=el("button","gx-one-b"+(cls?" "+cls:""),text);b.type="button";b.addEventListener("click",press);b.addEventListener("keydown",function(e){if(e.repeat&&(e.key==="Enter"||e.key===" "))e.preventDefault();});return b;}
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
    if(h){h=h.cloneNode(true);Array.prototype.forEach.call(h.querySelectorAll("button,.gx-n"),function(b){b.remove();});}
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
  /* Ghostex takes a moment to answer now and then; a card that waits longer for it says so. */
  function stateOf(card,left){return card.state!=="held"?card.state:card.sending&&(Date.now()-card.atMs>1200||left<=0)?"sending":left!=null&&left<=0?"sent":"held";}
  function lineOf(fold){if(!fold.line){fold.line=el("div","gx-one-line");fold.node.insertBefore(fold.line,fold.node.firstChild);}return fold.line;}
  function turn(fold){place.keep(function(){fold.open=!fold.open;draw();},{at:place.edge(fold.node,"top")});}
  /* The card's name and what went, or how to fold it again; a press shows the card and hides it. */
  function whatOf(fold,went){
    var what=el("button","gx-one-what");what.type="button";what.setAttribute("aria-expanded",fold.open?"true":"false");
    if(fold.open)what.append(el("span",null,"Hide the card"));
    else{what.setAttribute("data-gx-tip","Show the card");what.append(el("b",null,titleOf(fold)),el("span",null,went));}
    what.addEventListener("click",function(){turn(fold);});return what;
  }
  /* The line of a card the reader asked a Live page about (kit/card_page.js). Its question is still open, so the card shown under it takes answers. */
  function drawAsked(fold){
    var line=lineOf(fold),p=pages.at(fold),error=pages.error(fold)||(p.state==="failed"?p.failure:""),sig=JSON.stringify([p,error,fold.open,pages.off()]);
    if(line.__gxSig===sig)return;
    var had=line.contains(document.activeElement)?document.activeElement.className:"",how=pages.state(p),what=whatOf(fold,"Live page"),side=el("div","gx-one-side"),shown=el("span","gx-one-state gx-one-"+how[0]),act=null;
    line.__gxSig=sig;line.__gxState="";line.textContent="";
    var words=el("span",null,how[1]+(how.length>2&&!how[2]?"the agent":""));if(how[2])words.append(window.ghostex.__chatChip(how[2]));shown.append(words);shown.setAttribute("role","status");side.append(shown);
    if(p.state==="ready"){var a=link(p.url,"Open");if(p.title)a.setAttribute("data-gx-tip",p.title);side.append(a);}
    if(p.state==="failed"||p.late){act=button("","Ask again",function(){pages.ask(fold);});act.disabled=pages.off();}
    else if(p.state==="asked"&&p.canUnsend)act=button("gx-one-go","Unsend",function(){pages.unsend(fold);});
    else if(!fold.open)act=button("","Answer",function(){turn(fold);});
    if(act){act.classList.add("gx-one-act");side.append(act);}
    line.append(what,side);if(error)line.append(el("p","gx-one-error",error));
    if(had)focusOn(/gx-one-what/.test(had)||!act||act.disabled?what:act);
  }
  /* A press on "Live page" folds the card as a sent one, and Unsend opens it the same way. */
  function foldAsked(fold,back){
    var before=fold.node.getBoundingClientRect(),a=document.activeElement,mine=a===document.body||!a||fold.node.contains(a);
    pressedAt=performance.now();if(!back)fold.open=false;
    var moved=place.keep(draw,back?backAgain(fold):{show:fold});
    if(!back)rememberFold(fold,before,moved);
    if(mine)focusOn(back?fold.foot&&fold.foot.querySelector(".gx-one-page"):fold.line.querySelector(".gx-one-act"));
  }
  function drawLine(fold,card){
    var line=fold.line,state=stateOf(card,secondsLeft(fold)),left=state==="held"||state==="sending"?Math.max(0,secondsLeft(fold)||0):null,had=line&&line.contains(document.activeElement)?document.activeElement.className:"";
    var about=pages&&pages.ready(fold),sig=JSON.stringify([state,card.answers,card.thread,card.link,card.text,card.failure,fold.open,closed,fold.unit.busy,fold.unit.error,about]);
    line=lineOf(fold);
    if(line.__gxSig===sig)return;
    line.__gxSig=sig;line.__gxState=state;line.textContent="";
    var what=whatOf(fold,words(fold)),side=el("div","gx-one-side"),shown=el("span","gx-one-state gx-one-"+state,ONE_STATES[state]||ONE_STATES.sent);
    side.append(shown);shown.setAttribute("role","status");
    if(state==="working"&&card.thread)side.append(link(card.thread.url,card.thread.title||"Open the thread"));
    if(state==="finished"||state==="left"){
      if(card.link)side.append(link(card.link,card.text||"See the result"));
      else if(card.text)side.append(el("span",null,card.text));
      else if(card.thread&&state==="finished")side.append(link(card.thread.url,card.thread.title||"Open the thread"));
    }
    if(about)side.append(link(about.url,"Live page"));
    var act=null;
    if((state==="held"||state==="sending")&&!closed){act=button("gx-one-go","Unsend",function(){unsend(fold);});act.setAttribute("aria-label","Unsend");act.append(el("small",null,left?left+" s":""));}
    else if(state==="failed")act=button("gx-one-go","Send again",function(){again(fold,card);});
    else if(!closed&&(state==="sent"||state==="working"||state==="left"))act=button("","Change",function(){reopen(fold);});
    if(act){act.classList.add("gx-one-act");act.disabled=fold.unit.busy;side.append(act);}
    line.append(what,side);
    var said=fold.unit.error||(state==="failed"&&card.failure?card.failure+" It is saved here.":"");
    if(said)line.append(el("p",state==="failed"?"gx-one-error":null,said));
    /* The line was drawn anew under the keyboard: it stays on the same button. */
    if(had)focusOn(/gx-one-what/.test(had)||!act||act.disabled?what:act);
  }
  function focusOn(b){if(b&&!b.disabled)b.focus({preventScroll:true});}
  function drawFoot(fold){
    var unit=fold.unit,change=fold.qs.some(function(q){return !!reopened[q.key];}),whole=unit.qs.length===questions.length;
    var ready=unit.qs.every(has)&&(!change||unit.qs.some(edited)),show=!closed&&!previewing&&(change||!few);
    var foot=fold.foot;
    if(!foot){if(!show)return;foot=fold.foot=el("div","gx-one-foot");fold.qs[fold.qs.length-1].el.append(foot);}
    foot.hidden=!show;
    /* A press sends the whole group, so say which of it still needs an answer once this one has its own. */
    var blank=!change&&fold.qs.every(has)?unit.qs.filter(function(q){return !has(q);})[0]:null;
    var sig=JSON.stringify([change,unit.error,!!blank&&blank.key,pages&&!change?[!!pages.at(fold),pages.error(fold),pages.here()&&pages.tip()]:null]);
    if(foot.__gxSig!==sig){
      var had=foot.contains(document.activeElement)&&document.activeElement.classList.contains("gx-one-page");
      foot.__gxSig=sig;foot.textContent="";
      var n=unit.qs.length,offer=!!pages&&pages.here()&&!change&&!pages.at(fold),error=unit.error||(offer?pages.error(fold):""),said=error||(change?"Already sent. The agent will be told what changed.":blank?"These go together. Answer \u201c"+questionText(blank)+"\u201d too.":"");
      var acts=el("div","gx-one-acts");
      if(said){var say=el("span",error?"gx-one-said gx-one-error":"gx-one-said",said);say.setAttribute("role","status");foot.append(say);}
      if(offer){var ask=button("gx-one-page","Live page",function(){pages.ask(fold);});ask.prepend(oneIcon("page"));ask.setAttribute("data-gx-tip",pages.tip());if(pages.named())ask.setAttribute("data-gx-tip-chat",pages.named());ask.__gxOff=pages.off();acts.append(ask);}
      if(change)acts.append(button("",n>1?"Keep both as sent":"Keep as sent",function(){keep(fold);}));
      var go=button("gx-one-go",change?"Send the change":n===1?"Send this one":n===2?"Send both":"Send all "+n,function(){if(whole&&!change){unit.sure=true;host.send();unit.sure=false;}else press(fold,change?"change":"send");});
      if(!change)go.setAttribute("data-gx-tip",whole?(n>1?"These go together. ":"")+"Nothing else is left on this page.":n===1?"Sends only this card. The rest stays open.":"These go together. The rest stays open.");
      go.prepend(oneIcon("send"));go.classList.add("gx-one-act");acts.append(go);foot.append(acts);
      if(change&&n>2)foot.querySelector(".gx-one-b").textContent="Keep all as sent";
      if(had)focusOn(foot.querySelector(".gx-one-page")||foot.querySelector(".gx-one-b"));
    }
    Array.prototype.forEach.call(foot.querySelectorAll("button"),function(b){b.disabled=b.classList.contains("gx-one-act")?!ready:!!b.__gxOff;});
  }
  function draw(){
    folds.forEach(function(fold){
      var card=cardOf(fold),sent=!previewing&&!!card&&fold.qs.every(isSent),asked=!sent&&isAsked(fold),folded=sent||asked,look=!folded?"open":fold.open?"both":"line";
      if(sent){drawLine(fold,card);if(look==="both"&&fold.foot)fold.foot.hidden=true;}else{if(asked)drawAsked(fold);else fold.open=false;drawFoot(fold);}
      if(fold.line)fold.line.hidden=!folded;
      fold.node.classList.toggle("gx-one-sent",folded);fold.node.classList.toggle("gx-one-folded",look==="line");
      /* A card that folds now keeps the look it had until it is gone from sight; what went is put in place then. */
      if(!sent)fold.late=null;else if(look==="line"&&(fold.look==="open"||fold.late))fold.late=function(){seal(fold);host.redraw();if(fold.saves){fold.saves=false;host.save();}};else seal(fold);
      fold.look=look;
    });
    var held=!closed&&Object.keys(cards).some(function(k){return cards[k].state==="held";});
    if(held&&!ticker)ticker=setInterval(tick,250);else if(!held&&ticker){clearInterval(ticker);ticker=0;}
  }
  function tick(){
    folds.forEach(function(fold){
      var card=cardOf(fold),s=card&&card.state==="held"&&fold.look!=="open"&&fold.line&&fold.line.querySelector(".gx-one-act small"),left=s?secondsLeft(fold):null;
      if(left==null)return;
      if(stateOf(card,left)!==fold.line.__gxState)place.keep(function(){drawLine(fold,card);});
      if(s.isConnected&&s.textContent!==(left>0?left+" s":""))s.textContent=left>0?left+" s":"";
    });
  }
  /* A sent question shows what went and takes no more input. */
  function seal(fold){
    fold.qs.forEach(function(q){var went=cards[q.key]&&isSent(q)?flat(cards[q.key].answers):null;if(went==null||locked[q.key]===went)return;q.unlock();q.restore(cards[q.key].answers);q.lock();locked[q.key]=went;});
  }
  /* Brings each question in line with whether it is sent, and holds the reader's place meanwhile (`opt`, kit/steady.js; `opt.focus` is the card whose button gets the keyboard). */
  function settle(again,opt){
    var moved=place.keep(function(){
      questions.forEach(function(q){
        if(isSent(q)){if(again&&locked[q.key]!=null)locked[q.key]="";}
        else if(locked[q.key]!=null){delete locked[q.key];if(!closed)q.unlock();}
      });
      draw();host.redraw();
    },opt);
    if(opt&&opt.focus)focusIn(opt.focus);
    return moved;
  }
  function lay(){
    cards=Object.assign({},known);
    going.forEach(function(g){Object.keys(g.cards).forEach(function(k){if(g.cards[k])cards[k]=g.cards[k];else delete cards[k];});});
  }
  /* The cards as Ghostex has them now. The first press counts: a card another device sent folds here too, whatever was picked on it. */
  function take(next,opt){
    next=next||{};
    if(flat(next)!==flat(known))wait=0;
    known=next;lay();
    var pressing=going.some(function(g){return g.op!=="unsend";});
    Object.keys(until).concat(Object.keys(next)).forEach(function(k){
      var c=next[k],longer=!!c&&!!told[k]&&told[k]!==c.untilMs,at=c&&typeof c.leftMs==="number"?Date.now()+c.leftMs:0;
      /* The countdown started on the click, and never goes back up for the time the way there took. */
      if(at){if(longer||!(until[k]&&at>until[k]&&at-until[k]<1500))until[k]=at;}else if(!(cards[k]&&cards[k].sending))delete until[k];
    });
    /* A press of this device still on its way starts the wait again by itself. */
    told={};if(!pressing)Object.keys(next).forEach(function(k){told[k]=next[k].untilMs;});
    Object.keys(reopened).forEach(function(k){if(!cards[k])delete reopened[k];});
    /* Someone else's answers are on show: the reader's own come back with `start` when that ends. */
    if(previewing)return;
    settle(false,opt);plan();
  }
  function plan(){
    clearTimeout(timer);timer=0;
    if(document.visibilityState==="hidden")return;
    var next=0;
    Object.keys(known).forEach(function(k){
      var s=known[k].state,ms=s==="held"?(until[k]?until[k]-Date.now()+600:1):s==="sent"||s==="working"?Math.min(30000,wait||4000):0;
      if(ms)next=next?Math.min(next,Math.max(300,ms)):Math.max(300,ms);
    });
    if(pages&&pages.waits()){var more=Math.min(30000,wait||4000);next=next?Math.min(next,more):more;}
    if(next)timer=setTimeout(look,next);
  }
  function look(){
    clearTimeout(timer);timer=0;if(looking||previewing)return;
    looking=true;var at=asked;wait=Math.min(30000,(wait||4000)*1.4);
    api.__cards().then(function(j){
      looking=false;if(j&&pages){pages.meet(j.target);if(j.cardPages)pages.take(j.cardPages);}if(j&&typeof j.unsendMs==="number"){ONE_HOLD=j.unsendMs;holdKnown=true;}
      if(j&&at===asked&&!going.length&&!units.some(function(u){return u.busy;})){
        take(j.sentCards);
        if(j.answered&&!closed&&!previewing&&questions.every(function(q){return !!cards[q.key];})){var all={};questions.forEach(function(q){Object.assign(all,cards[q.key].answers);});host.done(all);}
      }
      plan();
    });
  }
  /* A change on its way is not with Ghostex yet, so the draft still says its card is open. */
  function keepReopened(){var keys=Object.keys(reopened);going.forEach(function(g){if(g.op==="change")keys=keys.concat(Object.keys(g.cards));});api.__saveDraft("reopened",keys.length?keys:null);}
  /* One press after the other: each answer holds all cards as they were at that moment, so an older one arriving last would open a card that was sent. `g`: `op`, `body`, `cards` (how the page shows it meanwhile, null for a card that is open again), `first` (what has to be done before it goes). */
  function ask(g,opt){
    asked++;going.push(g);lay();
    var moved=settle(false,opt);
    var turn=queue.then(function(){return g.first?g.first():null;}).then(function(){return api.__card(g.body);}).then(function(j){
      asked++;going.splice(going.indexOf(g),1);if(g.good)g.good(j.cards||{});take(j.cards);
    },function(e){
      asked++;going.splice(going.indexOf(g),1);if(e&&e.cards)known=e.cards;lay();
      take(known,g.bad?g.bad(e&&e.message||"Not sent. Try again."):null);
      /* No answer is not a no: the card may have arrived all the same. */
      if(!(e&&e.cards))setTimeout(look,1500);
      throw e;
    });
    queue=turn.catch(function(){});
    return{turn:turn,moved:moved};
  }
  /* The reader pressed the same cards again before the first press failed: only the later one counts. */
  function pressedAgain(unit){return going.some(function(g){return g.unit===unit&&g.op!=="unsend";});}
  function idle(){return queue.then(function(){return going.length?idle():null;});}
  /* The keyboard goes along with the card, unless the reader is somewhere else by now. */
  function focusIn(fold){
    var a=document.activeElement;if(a&&a!==document.body&&a.isConnected&&!fold.node.contains(a))return;
    focusOn(fold.line&&!fold.line.hidden?fold.line.querySelector(".gx-one-act"):fold.foot&&!fold.foot.hidden?fold.foot.querySelector(".gx-one-act"):null);
  }
  function seen(fold){var r=fold.node.getBoundingClientRect(),see=place.sight(fold.node);return r.bottom>see.top&&r.top<see.low;}
  /* A card opens the way it folded: up from its bottom edge when it folded down to it, and to the very same place while the reader has not scrolled since. */
  function backAgain(fold){
    var b=fold.back;if(!seen(fold))return{};
    if(!b)return{at:place.edge(fold.node,"top")};
    return{at:place.edge(fold.node,b.side),to:Math.abs(b.s.scrollTop-b.scroll)<2?b.from:null};
  }
  /* Which edge of the pressed card held still, for the way back. */
  function rememberFold(fold,before,moved){
    var see=place.sight(fold.node),side=before.top<see.top?"bottom":"top";
    fold.back=moved&&{side:side,from:before[side],scroll:moved.scroll,s:moved.s};
  }
  /* A card the reader asked a Live page about, whose pick is still only what the page suggested (a note is no pick; `chose`, kit/setup.js): it is not answered yet. */
  function undecided(q){
    if(!has(q))return true;
    var was={};try{was=JSON.parse(q.suggested)||{};}catch(e){}
    return !q.chose&&was[q.key]!=null&&flat(own(q)[q.key])===flat(was[q.key]);
  }
  function waitsForPage(unit){return foldsOf(unit).some(function(f){return isAsked(f)&&f.qs.some(undecided);});}
  /* The questions the page's Send leaves open: such cards, and what goes together with them. The rest goes as ever and the page closes; Ghostex keeps it open for these (cards.rs `send_but`). `sure` is that card's own "Send this one", where it is all the page asks. */
  function waiting(){
    if(units.some(function(u){return u.sure;}))return[];
    var out=[];units.filter(waitsForPage).forEach(function(u){u.qs.forEach(function(q){if(!cards[q.key])out.push(q.key);});});return out;
  }
  function press(fold,op){
    /* Not a script's click (`pressed` in theme.rs). */
    if(api.__pressed&&!api.__pressed())return;
    var why=host.busy(),unit=fold.unit,given={},shown={},now=Date.now(),before=fold.node.getBoundingClientRect(),name="\u201c"+titleOf(fold)+"\u201d";
    if(why){unit.error=why;draw();return;}
    /* The page's last card answers the page, so words in "Anything else?" must be with Ghostex before it goes: they wait for Submit then. */
    var last=questions.every(function(q){return !!cards[q.key]||q.unit===unit;});
    unit.error="";
    unit.qs.forEach(function(q){given[q.key]=own(q);shown[q.key]={state:"held",answers:given[q.key],atMs:now,changed:op==="change",sending:true};if(op==="change"){earlier[q.key]=cards[q.key];delete reopened[q.key];}});
    /* Cards sent within the same seconds go together, so a new one starts the wait again for all of them. */
    Object.keys(cards).filter(function(k){return cards[k].state==="held";}).concat(Object.keys(shown)).forEach(function(k){until[k]=now+ONE_HOLD;});told={};
    pressedAt=performance.now();foldsOf(unit).forEach(function(f){f.open=false;});
    var sent=ask({op:op,unit:unit,body:{op:op,cards:given},cards:shown,
      first:last?function(){return host.saved().then(function(ok){if(!ok)throw new Error("Your notes aren't saved yet. Try again in a moment.");});}:null,
      good:function(){keepReopened();host.save();},
      bad:function(message){
        if(pressedAgain(unit))return null;
        unit.error=message;foldsOf(unit).forEach(function(f){f.open=isAsked(f);});if(op==="change")unit.qs.forEach(function(q){if(known[q.key])reopened[q.key]=true;});keepReopened();
        if(!seen(fold)){host.say(name+" was not sent. "+message);return null;}
        return Object.assign(backAgain(fold),{focus:fold});
      }},{show:fold,focus:fold});
    rememberFold(fold,before,sent.moved);
    sent.turn.catch(function(){});
  }
  function unsend(fold){
    var unit=fold.unit,shown={};
    /* An unsent change is open again as it was typed; the agent still has the earlier one. */
    unit.qs.forEach(function(q){var c=cards[q.key];shown[q.key]=c&&c.changed?earlier[q.key]||{state:"sent",answers:{},atMs:0}:null;if(shown[q.key])reopened[q.key]=true;});
    unit.error="";foldsOf(unit).forEach(function(f){f.open=true;});
    ask({op:"unsend",unit:unit,body:{op:"unsend",keys:unit.qs.map(function(q){return q.key;})},cards:shown,
      good:function(next){unit.qs.forEach(function(q){if(next[q.key])reopened[q.key]=true;});keepReopened();},
      bad:function(message){
        if(pressedAgain(unit))return null;
        /* A card that holds something else than what was sent stays open, or that edit would be gone: typed since, or a change that failed just before this. During a preview the page shows someone else's answers. */
        if(!previewing)unit.qs.forEach(function(q){if(cards[q.key]&&flat(own(q))!==flat(cards[q.key].answers))reopened[q.key]=true;else delete reopened[q.key];});
        keepReopened();foldsOf(unit).forEach(function(f){f.open=false;});
        if(unit.qs.some(function(q){return !!known[q.key];})&&!(unit.error&&unit.qs.some(edited)))unit.error=message;
        return{show:fold};
      }
    },Object.assign(backAgain(fold),{focus:fold})).turn.catch(function(){});
  }
  function again(fold,card){
    var unit=fold.unit;unit.busy=true;unit.error="";place.keep(draw);
    api.retryDelivery(card.delivery).then(function(){unit.busy=false;asked++;look();place.keep(draw);},function(e){unit.busy=false;unit.error=e&&e.message||"Not sent. Try again.";place.keep(draw);});
  }
  /* A card opened for a change starts at its line; one that was shown already only gets its buttons back. */
  function reopen(fold){
    var see=place.sight(fold.node),head=fold.qs[0].el.querySelector(".gx-q-head");
    var opt=fold.open?{at:place.edge(head,"top"),still:true}:{at:place.edge(fold.node,"top"),to:Math.max(see.top,fold.node.getBoundingClientRect().top)};
    fold.unit.error="";fold.unit.qs.forEach(function(q){reopened[q.key]=true;});keepReopened();opt.focus=fold;settle(false,opt);
  }
  function keep(fold){
    fold.unit.error="";folds.forEach(function(f){if(f.unit===fold.unit)f.saves=true;});fold.unit.qs.forEach(function(q){delete reopened[q.key];if(locked[q.key]!=null)locked[q.key]="";});keepReopened();
    settle(false,{show:fold,focus:fold});
  }
  /* The second click of a double click would land on what moved under the pointer: Unsend, or the next card's answer. */
  document.addEventListener("click",function(e){if(e.detail>1&&performance.now()-pressedAt<350){e.preventDefault();e.stopPropagation();}},true);
  /* The page's own refresh may be older than the last press, so it only says that it is worth a look. */
  function states(all){return flat(Object.keys(all||{}).sort().map(function(k){var c=all[k];return[k,c.state,c.atMs,c.link,c.text,c.thread&&c.thread.url];}));}
  document.addEventListener("gx-page-meta",function(){if(api.sentCards!==undefined&&states(api.sentCards)!==states(known))look();});
  document.addEventListener("visibilitychange",function(){if(document.visibilityState!=="hidden"&&(Object.keys(cards).length||pages&&pages.waits())){wait=0;look();}});
  return{
    isSent:isSent,waiting:waiting,
    /* Folded to its line: sent, or waiting for a Live page about it. */
    isShut:function(q){return isSent(q)||folds.some(function(f){return f.look==="line"&&f.qs.indexOf(q)>=0;});},
    /* How many questions are still open once some were sent, else null. */
    left:function(){var n=sentCount();return n?questions.length-n:null;},
    count:function(){var n=sentCount(),N=questions.length;return n?{long:n===N||closed?"All "+N+" sent":n+" sent \u00b7 "+(N-n)+" left",short:(closed?N:n)+"/"+N,all:n===N||closed}:null;},
    /* Follows a pick or a note on an open card. */
    sync:function(){folds.forEach(function(f){if(f.look==="open"||isAsked(f))f.unit.error="";});draw();},
    /* The page's answers were just put in place (the page opened, a newer draft came, a preview ended): sent cards go back to what went. */
    start:function(){
      var kept=api.__draft("reopened");reopened={};
      if(!closed&&Array.isArray(kept))kept.forEach(function(k){if(cards[k])reopened[k]=true;});
      settle(true,{still:true});
      /* The first look also says how long a card waits. */
      if(Object.keys(cards).length||(folds.length&&!holdKnown)||pages&&pages.waits())look();
    },
    preview:function(on){previewing=on;place.keep(draw,{still:true});if(!on)plan();},
    /* Submit sends what is left, once Ghostex answered every press, or it would send that card a second time. A card open for a change goes first, or its edit would be lost: the rest leaves it out. */
    changes:function(){
      var self=this;
      if(going.length)return function(){return idle().then(function(){var more=self.changes();return more?more():null;});};
      var given={},shown={},some=false,blank=units.filter(function(u){return u.qs.some(edited)&&!u.qs.every(has);})[0];
      if(blank)return function(){
        var q=blank.qs.filter(function(q){return !has(q);})[0],fold=folds.filter(function(f){return f.qs.indexOf(q)>=0;})[0];
        if(!seen(fold))fold.node.scrollIntoView({block:"center",behavior:"smooth"});
        return Promise.reject(new Error("You changed a card you already sent, but \u201c"+questionText(q)+"\u201d has no answer. Answer it, or keep the card as sent."));
      };
      units.forEach(function(u){if(u.qs.some(edited)&&u.qs.every(has))u.qs.forEach(function(q){given[q.key]=own(q);shown[q.key]=cards[q.key];some=true;});});
      return some?function(){return ask({op:"change",body:{op:"change",cards:given},cards:shown,good:function(){reopened={};keepReopened();}}).turn;}:null;
    },
    /* The page is answered or takes no answers: no more Unsend or Change, and the lines still follow the work. */
    close:function(){closed=true;reopened={};settle(true);plan();}
  };
}
