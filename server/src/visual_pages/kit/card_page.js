/* "Live page", left of "Send this one" (kit/send_one.js): asks the agent that made this page for a Live page about one card, with the reader's picks and note so far. It is no answer, so the question stays open. The rules are on server/src/visual_pages/card_pages.rs, which keeps the requests (`ghostex.cardPages`, by the card's first question) and answers the page's `/card`.
   CDXC:LivePages 2026-12-30 DECISION: User, of the line under an asked card ("Asked Ghostex PM for a Live page, because the chat of GitHub triage is closed."): "this is too long and explain unnecessary stuff please just say who it was sent to that's it and we must collapse the question like we do for send this one as soon as i click live page on one of them (can click unsend on the collapsed one)", and of this button and "Send this one": "just please make both of them have an icon". So an asked card folds on the click to a line that says "Sent to <chat>" with Unsend; where Unsend is over, "Answer" opens the card.
   A press shows at once, as a sent card does: `known` is what Ghostex said last, `going` the press it has not answered yet, per card. `lend` is what sendOne lends: `titleOf(fold)`, `own(q)`, `draw()`, `fold(fold,back)`, which draws with the card folding (or opening, `back`), and `look()`, which asks Ghostex how things stand. Returns null where Ghostex takes no such requests: an older one says nothing of `cardPages`, and a page without an agent has no `target`. */
var ONE_ICONS={page:'<path d="M14 3v4a1 1 0 0 0 1 1h4"/><path d="M17 21h-10a2 2 0 0 1-2-2v-14a2 2 0 0 1 2-2h7l5 5v11a2 2 0 0 1-2 2M9 9h1M9 13h6M9 17h6"/>',send:'<path d="M10 14l11-11"/><path d="M21 3l-6.5 18a.55.55 0 0 1-1 0l-3.5-7l-7-3.5a.55.55 0 0 1 0-1l18-6.5"/>'};
function oneIcon(name){var s=el("span","gx-one-icon");s.setAttribute("aria-hidden","true");s.innerHTML='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">'+ONE_ICONS[name]+"</svg>";return s;}
function cardPages(lend){
  var api=window.ghostex;
  if(!api.cardPages)return null;
  /* The page is served without its chat and hears of it from Ghostex a moment later (`meet`: with sendOne's first look, or a refresh); until then, and for a page without a chat, there is no button. A page that was just sent names its chat no more, and the cards are still drawn once. */
  var chat=api.target||null;
  function target(){return api.target||chat||{};}
  function meet(t){if(!t)return;var news=!chat||chat.title!==t.title||chat.canAskForChanges!==t.canAskForChanges;chat=t;if(news)lend.draw();}
  document.addEventListener("gx-page-meta",function(){meet(api.target);});
  var known=api.cardPages,going={},errors={},queue=Promise.resolve();
  function keyOf(fold){return fold.qs[0].key;}
  function at(fold){var p=going[keyOf(fold)]||known[keyOf(fold)];return p&&!p.gone?p:null;}
  function who(p){return p&&p.to||target().title||"the agent";}
  /* The card's words as the reader sees them, without its questions, and the links in it. */
  function read(fold){
    var node=fold.node,out={text:"",links:[]};if(node===fold.qs[0].el)return out;
    var copy=node.cloneNode(true);
    Array.prototype.forEach.call(copy.querySelectorAll("gx-question,.gx-one-line,.gx-one-foot,script,style,button,svg,.gx-n"),function(n){n.remove();});
    Array.prototype.forEach.call(copy.querySelectorAll("a[href]"),function(a){var url=a.href;if(/^https?:/.test(url)&&out.links.indexOf(url)<0&&out.links.length<8)out.links.push(url);});
    Array.prototype.forEach.call(copy.querySelectorAll("p,li,h1,h2,h3,h4,h5,h6,br,div,figure,figcaption,summary,tr"),function(n){n.after("\n");});
    out.text=copy.textContent.replace(/[ \t]+/g," ").replace(/ *\n\s*/g,"\n").trim().slice(0,4000);
    return out;
  }
  /* One press after the other, so an Unsend never overtakes what it takes back. */
  function send(fold,body,shown){
    var key=keyOf(fold);going[key]=shown;delete errors[key];lend.fold(fold,!!shown.gone);
    queue=queue.then(function(){return api.__card(Object.assign({key:key},body));}).then(function(j){
      if(going[key]===shown)delete going[key];take(j.cardPages);lend.look();
    },function(e){
      var last=going[key]===shown;if(last)delete going[key];
      if(e&&e.cardPages)known=e.cardPages;else setTimeout(lend.look,1500);
      if(!last){lend.draw();return;}
      errors[key]=e&&e.message||"Not sent. Try again.";lend.fold(fold,!at(fold));
    });
  }
  function ask(fold){
    /* Not a script's click (`pressed` in theme.rs). */
    if(api.__pressed&&!api.__pressed())return;
    var card=read(fold),answers={},t=target();
    fold.qs.forEach(function(q){Object.assign(answers,lend.own(q));});
    send(fold,{op:"live-page",keys:fold.qs.map(function(q){return q.key;}),title:lend.titleOf(fold),text:card.text,links:card.links,answers:answers,untouched:fold.qs.filter(function(q){return !q.chose;}).map(function(q){return q.key;})},
      {state:"asked",to:t.title,atMs:Date.now(),canUnsend:true});
  }
  function take(next){
    next=next||{};if(JSON.stringify(next)===JSON.stringify(known))return;
    known=next;errors={};lend.draw();
  }
  return{
    at:at,ask:ask,
    here:function(){return !!(api.target||chat);},meet:meet,
    error:function(fold){return errors[keyOf(fold)]||"";},
    unsend:function(fold){send(fold,{op:"unsend-live-page"},{gone:true});},
    /* No chat is left that could make one. */
    off:function(){return target().canAskForChanges===false;},
    tip:function(){return target().canAskForChanges===false?target().hint||"The chat this page came from is closed.":"Asks "+who()+" to explain this card on a Live page. The question stays open.";},
    /* The chat `tip` names, for its chip (kit.rs `showTip`). */
    named:function(){return target().canAskForChanges===false?"":target().title||"";},
    /* How an asked card's line looks: the kind of its dot, its words, and the chat they end with. */
    state:function(p){
      return p.state==="ready"?["finished","Ready"]:p.state==="failed"?["failed","Not sent yet"]:p.late?["sent","No Live page yet"]:[p.state==="working"?"working":"sent","Sent to ",p.to||target().title||""];
    },
    /* The page about a card that was sent: only its link. */
    ready:function(fold){var p=at(fold);return p&&p.state==="ready"?p:null;},
    take:function(next){if(!Object.keys(going).length)take(next);},
    /* Whether Ghostex should be asked again how a request gets on. */
    waits:function(){return Object.keys(known).some(function(k){return known[k].state==="asked"||known[k].state==="working";});}
  };
}
