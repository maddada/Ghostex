/* "Live page", left of "Send this one" (kit/send_one.js): asks the agent that made this page for a Live page about one card, with the reader's picks and note so far. It is no answer, so the card stays open. The user's decision and the rules are on server/src/visual_pages/card_pages.rs, which keeps the requests (`ghostex.cardPages`, by the card's first question) and answers the page's `/card`.
   A press shows at once, as a sent card does: `known` is what Ghostex said last, `going` the press it has not answered yet, per card. `lend` is what sendOne lends: `questions`, `titleOf(fold)`, `own(q)`, `button(cls,text,press)`, `draw()` and `look()`, which asks Ghostex how things stand. Returns null where Ghostex takes no such requests: an older one says nothing of `cardPages`, and a page without an agent has no `target`. */
function cardPages(lend){
  var api=window.ghostex;
  if(!api.cardPages||!api.target)return null;
  var known=api.cardPages,going={},errors={},pressedAt=-1000;
  function keyOf(fold){return fold.qs[0].key;}
  function at(fold){return going[keyOf(fold)]||known[keyOf(fold)]||null;}
  function flat(v){return JSON.stringify(v);}
  function who(p){return p&&p.to||api.target.title||"the agent";}
  /* What the line under an asked card says. */
  function words(p){
    var name=who(p),ask="Asked "+name+" for a Live page";
    if(p.state==="ready")return"The Live page is ready.";
    if(p.late)return name+" hasn\u2019t sent the Live page yet.";
    if(p.state==="working")return name+" is making the Live page.";
    if(p.state==="failed")return"Not asked: "+(p.failure||"it didn\u2019t reach "+name+".");
    return p.toState==="asleep"?ask+". It wakes up for this.":p.toState==="working"?ask+". It starts when it\u2019s done with its current work.":p.toState==="finished_reopen"?ask+". Its chat opens again for this.":p.toState==="coordinator_fallback"?ask+", because the chat this page came from is closed.":ask+".";
  }
  function tip(){
    var t=api.target;if(t.canAskForChanges===false)return t.hint||"The chat this page came from is closed.";
    return"Asks "+who()+" for a page that explains this card. It\u2019s not an answer.";
  }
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
  function send(fold,body,shown){
    var key=keyOf(fold),g=going[key]=shown;delete errors[key];lend.draw();
    api.__card(Object.assign({key:key},body)).then(function(j){
      if(going[key]===g)delete going[key];take(j.cardPages);lend.look();
    },function(e){
      if(going[key]===g)delete going[key];errors[key]=e&&e.message||"Not sent. Try again.";
      if(e&&e.cardPages)known=e.cardPages;else setTimeout(lend.look,1500);
      lend.draw();
    });
  }
  function ask(fold){
    /* Not a script's click (`pressed` in theme.rs). */
    if(api.__pressed&&!api.__pressed())return;
    var card=read(fold),answers={},t=api.target;pressedAt=performance.now();
    fold.qs.forEach(function(q){Object.assign(answers,lend.own(q));});
    send(fold,{op:"live-page",keys:fold.qs.map(function(q){return q.key;}),title:lend.titleOf(fold),text:card.text,links:card.links,answers:answers,untouched:fold.qs.filter(function(q){return !q.mine;}).map(function(q){return q.key;})},
      {state:"asked",to:t.title,toState:t.state,atMs:Date.now(),canUnsend:true,sending:true});
  }
  function unsend(fold){pressedAt=performance.now();send(fold,{op:"unsend-live-page"},{gone:true});}
  function take(next){
    next=next||{};if(flat(next)===flat(known))return;
    known=next;lend.draw();
  }
  function open(p){var a=el("a","gx-one-b","Open");a.href=p.url;a.target="_blank";a.rel="noopener";if(p.title)a.setAttribute("data-gx-tip",p.title);return a;}
  /* The second click of a double click would land on the button that took this one's place. */
  function once(run){return function(){if(performance.now()-pressedAt>=350)run();};}
  return{
    /* What decides how a card's part looks, for the caller's own signature. */
    sig:function(fold){return[at(fold),errors[keyOf(fold)]||"",api.target.title,api.target.canAskForChanges];},
    /* {said, state, error, button}: the line and the button of an open card. */
    part:function(fold){
      var p=at(fold),error=errors[keyOf(fold)]||"";
      if(p&&p.gone)p=null;
      if(!p||p.late||p.state==="failed"){
        var b=lend.button("gx-one-page",p?"Ask again":"Live page",once(function(){ask(fold);}));
        b.setAttribute("data-gx-tip",tip());b.__gxOff=api.target.canAskForChanges===false;
        return{said:error||(p?words(p):""),state:p?p.state==="failed"?"failed":"sent":"",error:!!error||!!p&&p.state==="failed",button:b};
      }
      var act=p.state==="ready"?open(p):p.state==="asked"&&p.canUnsend?lend.button("gx-one-page","Unsend",once(function(){unsend(fold);})):null;
      return{said:error||words(p),state:p.state==="ready"?"finished":p.state==="working"?"working":"sent",error:!!error,button:act};
    },
    /* The page about a card that was sent: only its link. */
    ready:function(fold){var p=at(fold);return p&&p.state==="ready"?p:null;},
    take:function(next){if(!Object.keys(going).length)take(next);},
    /* Whether Ghostex should be asked again how a request gets on. */
    waits:function(){return Object.keys(known).some(function(k){return known[k].state==="asked"||known[k].state==="working";});}
  };
}
