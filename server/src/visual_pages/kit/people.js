/* The people who answered a shared page (setup.js `setupOutsideAnswers`), on the owner's page only: a letter for each of them at every question they answered. A click puts that person's answer on this question, a name at the top all of theirs. It only fills the page; the owner's Submit sends.
   CDXC:Sharing 2026-12-26 DECISION: User: "I can apply their answer on just 1 question and apply answer from someone else on diff question ... i want dots for ex somewhere where i can hover then click on those to apply for single question", then picked "B. Dots at each question" on the page "Shared pages: apply answers from different people" (Q2976) with the note "just 1 letter for each person with different color inside outline and if same first letter then use the first letter that doesn't conflict in their name and each person different nice color pls / hovering shows me name of person". That page's rules hold here: Back to mine brings the owner's own pick back, their own note always stays with the other's under it by name, someone who only wrote a note leaves the pick alone, and a question they left blank keeps the owner's answer.
   `raw` is every answer in the order it came, `list` the latest of each person. `host` is what setup.js lends: `questions()` (the notes box as the last one), `open(q)` says whether an answer can still be put there, `off()` whether the page takes none at all, `answer(q)` its answer as text to compare, `mine(q[, on])` reads or puts back whether it counts as the owner's own, `changed()` after a fill, `everything()` and `restore(all)` for Undo, `see(entry)` opens someone's answers.
   `update(raw,list)` takes in who answered meanwhile (CDXC:Sharing 2026-12-29 in theme.rs): the entries of `list` stay the same objects, letters and colours stay with their people, a new letter goes after the ones that stand, and an answer the owner had taken from someone who then changed it stays as it is, with the letter free to take the new one.
   What was taken is kept in the draft as `taken`, by question key: `pick` whose pick shows, `own` the owner's pick under it, `theirs` the pick as it was put there, `from` that person's pick when it was taken, `notes` `[name, what follows the question's key, the text as it was added]`, `was` and `mine` the question before anything was taken. */
var WHO_HUES=[255,55,345,150,300,95,195,25,125,325,225,275];
function people(raw,list,host){
  var faces={},used={},taken={},filling=false,undo=null,card=null,cardFor=null,shade=null,toast=null,touch=false,bars=[];
  function lettersOf(name){return Array.from(name).filter(function(c){return /[\p{L}\p{N}]/u.test(c);}).map(function(c){var up=c.toUpperCase();return Array.from(up).length===1?up:c;});}
  /* A name with no free letter of its own gets a spare one, never the letter somebody else's name starts with. */
  function meet(raw){
    var firsts=raw.map(function(item){return lettersOf(item.by)[0];}),spare=Array.from("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789").sort(function(a,b){return(firsts.indexOf(a)>=0)-(firsts.indexOf(b)>=0);});
    raw.forEach(function(item){
      var name=item.by,key=name.toLowerCase();if(faces[key])return;
      var own=lettersOf(name),count=Object.keys(faces).length;
      var letter=own.concat(spare).filter(function(c){return !used[c];})[0]||own[0]||"?";
      used[letter]=true;faces[key]={letter:letter,hue:count<WHO_HUES.length?WHO_HUES[count]:Math.round(count*137.5)%360};
    });
  }
  meet(raw);
  function face(name,tag){var f=faces[name.toLowerCase()]||{letter:"?",hue:0},e=el(tag||"span","gx-face",f.letter);e.style.setProperty("--gx-who",f.hue);if(!tag)e.setAttribute("aria-hidden","true");return e;}
  /* Gives a name's own pill, label or banner that person's colour (people.css). */
  function tint(node,name){node.style.setProperty("--gx-who",(faces[name.toLowerCase()]||{hue:0}).hue);}
  function own(q){var out={};q.collect(out);return out;}
  /* A pick as the question can show it, or null. */
  function pickIn(q,a){
    var v=a[q.key];if(q.words||v==null)return null;
    if(q.menus)return typeof v==="object"&&!Array.isArray(v)&&Object.keys(v).length?v:null;
    var on=(Array.isArray(v)?v:[v]).filter(function(p){return q.choices.some(function(c){return c.value===p;});});
    return !on.length?null:q.multiple?on:on[0];
  }
  function notesIn(q,a){
    return Object.keys(a).filter(function(k){return q.words?k===q.key:k===q.key+" (note)"||k.indexOf(q.key+" \u00b7 ")===0&&/ \(note\)$/.test(k);}).map(function(k){
      var text=typeof a[k]==="string"?a[k].replace(/\r\n?/g,"\n").trim():"";return{rest:k.slice(q.key.length),text:q.words&&text===SKIPPED?"":text};
    }).filter(function(n){return !!n.text;});
  }
  function offer(p,q){var o={pick:pickIn(q,p.answers),notes:notesIn(q,p.answers)};return o.pick==null&&!o.notes.length?null:o;}
  function flat(v){return v&&typeof v==="object"&&!Array.isArray(v)?"{"+Object.keys(v).sort().map(function(k){return k+":"+flat(v[k]);}).join()+"}":JSON.stringify(v);}
  function words(q,v){
    if(v==null)return"";
    if(q.menus)return Object.keys(v).map(function(name){var s=q.el.querySelector('select[name="'+CSS.escape(name)+'"]'),o=s&&Array.prototype.filter.call(s.options,function(o){return o.value===v[name];})[0];return o?o.textContent.trim():v[name];}).filter(Boolean).join(", ");
    return(Array.isArray(v)?v:[v]).map(function(p){var c=q.choices.filter(function(c){return c.value===p;})[0];return c?c.label:p;}).join(", ");
  }
  /* Whether that person changed what was taken from them. */
  function changedSince(p,s,o){
    if(s.pick===p.by&&s.from!==undefined&&s.from!==flat(o.pick))return true;
    return s.notes.some(function(n){return n[0]===p.by&&!o.notes.some(function(m){return m.rest===n[1]&&p.by+": "+m.text===n[2];});});
  }
  function has(p,q){var s=taken[q.key],o=s&&offer(p,q);return !!o&&(o.pick!=null?s.pick===p.by:s.notes.some(function(n){return n[0]===p.by;}))&&!changedSince(p,s,o);}
  /* The question's answers with the added notes out of them. One the owner wrote into is theirs now: it stays, and stops being the other's. */
  function without(q,s,by){
    var a=own(q);
    s.notes=s.notes.filter(function(n){
      if(by&&by.indexOf(n[0])<0)return true;
      var k=q.key+n[1],text=typeof a[k]==="string"&&a[k]!==SKIPPED?a[k]:"",at=("\n"+text+"\n").indexOf("\n"+n[2]+"\n");
      if(at<0)return false;
      a[k]=(text.slice(0,Math.max(0,at-1))+text.slice(at+n[2].length)).trim();
      return !by;
    });
    return a;
  }
  /* What the page shows now against what was put there: the owner's own change ends "Ben's answer". */
  function settle(q){
    var s=taken[q.key];if(!s)return false;
    var before=JSON.stringify(s),a=own(q);
    if(s.pick&&flat(pickIn(q,a))!==s.theirs){delete s.pick;delete s.own;delete s.theirs;delete s.from;}
    s.notes=s.notes.filter(function(n){var text=a[q.key+n[1]];return typeof text==="string"&&("\n"+text+"\n").indexOf("\n"+n[2]+"\n")>=0;});
    if(!s.pick&&!s.notes.length)delete taken[q.key];
    return !taken[q.key]||JSON.stringify(taken[q.key])!==before;
  }
  function put(q,a){if(!q.words&&!q.menus&&pickIn(q,a)==null)a[q.key]=SKIPPED;q.restore(a);}
  function fill(p,q){
    var o=offer(p,q),s=taken[q.key]||{notes:[],was:host.answer(q),mine:host.mine(q)};if(!o)return;
    var old=changedSince(p,s,o)?[p.by]:[],a=own(q);
    if(o.pick!=null){
      if(s.pick)old.push(s.pick);else s.own=pickIn(q,a);
    }
    if(old.length)a=without(q,s,old);
    if(o.pick!=null){s.pick=p.by;s.from=flat(o.pick);a[q.key]=o.pick;}
    /* They took their pick back and left a note. */
    else if(old.length&&s.pick===p.by){a[q.key]=s.own==null?SKIPPED:s.own;delete s.pick;delete s.own;delete s.from;}
    o.notes.forEach(function(n){
      if(s.notes.some(function(x){return x[0]===p.by&&x[1]===n.rest;}))return;
      var k=q.key+n.rest,text=typeof a[k]==="string"&&a[k]!==SKIPPED?a[k].trim():"",add=p.by+": "+n.text;
      a[k]=text?text+"\n"+add:add;s.notes.push([p.by,n.rest,add]);
    });
    put(q,a);s.theirs=flat(pickIn(q,own(q)));taken[q.key]=s;
    /* Taking the very pick the page suggests is still the owner's choice. */
    host.mine(q,true);
  }
  function clear(q){
    var s=taken[q.key];if(!s)return;
    var a=without(q,s);if(s.pick)a[q.key]=s.own==null?SKIPPED:s.own;
    delete taken[q.key];put(q,a);
    if(host.answer(q)===s.was)host.mine(q,s.mine);
  }
  /* Whose answers go out with the owner's (taken.rs). */
  function tell(){
    var told={};host.questions().forEach(function(q){var s=taken[q.key];if(!s)return;var by=s.notes.map(function(n){return n[0];});told[q.key]={pick:s.pick||q.text&&by[0]||"",notes:by};});
    if(ghostex.__setTaken)ghostex.__setTaken(Object.keys(told).length?told:null);
  }
  function save(){if(ghostex.__saveDraft)ghostex.__saveDraft("taken",Object.keys(taken).length?taken:null);tell();}
  function filled(work){hide();drop();filling=true;try{work();}finally{filling=false;}save();host.changed();paint();}
  function use(p,q){if(can(p,q))filled(function(){if(has(p,q))clear(q);else fill(p,q);});}
  function useAll(p){
    var before={answers:host.everything(),taken:JSON.stringify(taken),mine:host.questions().map(function(q){return[q,host.mine(q),host.answer(q)];})},n=0;
    filled(function(){host.questions().forEach(function(q){if(can(p,q)&&offer(p,q)&&!has(p,q)){fill(p,q);n++;}});});
    say(n?p.by+"\u2019s answers are on your page":p.by+"\u2019s answers were already on your page",n?function(){
      filled(function(){taken=JSON.parse(before.taken);host.restore(before.answers);before.mine.forEach(function(m){if(host.answer(m[0])===m[2])host.mine(m[0],m[1]);});});
    }:null);
  }
  /* One line at the bottom, until the next change or a few seconds pass. */
  function drop(){if(!toast)return;clearTimeout(toast.timer);toast.node.remove();toast=null;}
  function say(text,back){
    drop();var node=el("div");node.id="gx-used";node.setAttribute("role","status");node.append(el("span",null,text));
    if(back){var b=el("button","gx-from-back","Undo");b.type="button";b.addEventListener("click",back);node.append(b);}
    document.body.append(node);toast={node:node,timer:setTimeout(drop,9000)};
  }
  function when(p){try{var d=new Date(p.answeredAt);if(isNaN(d))return"";return d.toDateString()===new Date().toDateString()?d.toLocaleTimeString([],{hour:"numeric",minute:"2-digit"}):d.toLocaleDateString([],{month:"short",day:"numeric"});}catch(e){return"";}}
  /* The one floating piece: a person's answer beside their letter, the two choices behind a name at the top, or, for a finger, either of them at the bottom of the page. */
  function hide(){
    if(!card||!cardFor)return;
    cardFor.removeAttribute("aria-describedby");if(cardFor.hasAttribute("aria-expanded"))cardFor.setAttribute("aria-expanded","false");cardFor=null;
    if(card.hidePopover&&card.matches(":popover-open"))card.hidePopover();card.hidden=true;if(shade)shade.remove();
  }
  function show(at,look,build){
    hide();
    if(!card){card=el("div");card.id="gx-who";if(card.showPopover)card.setAttribute("popover","manual");}
    card.className=look;card.textContent="";card.setAttribute("role",look==="gx-who-tip"?"tooltip":look==="gx-who-menu"?"menu":"dialog");build(card);
    if(!card.isConnected)document.body.append(card);
    card.hidden=false;card.style.left=card.style.top="";cardFor=at;
    if(look==="gx-who-sheet"){
      shade=shade||el("div");shade.id="gx-who-shade";shade.onclick=hide;if(shade.showPopover)shade.setAttribute("popover","manual");document.body.append(shade);if(shade.showPopover)shade.showPopover();
      if(card.showPopover)card.showPopover();return;
    }
    if(card.showPopover)card.showPopover();
    var r=at.getBoundingClientRect(),w=card.offsetWidth,h=card.offsetHeight,vw=document.documentElement.clientWidth||innerWidth,x=Math.min(Math.max(r.left+r.width/2-w/2,8),Math.max(8,vw-w-8)),y=r.bottom+7;
    if(y+h>innerHeight-8)y=Math.max(8,r.top-7-h);
    card.style.left=Math.round(x)+"px";card.style.top=Math.round(y)+"px";
  }
  function facts(p,q,box){
    var o=offer(p,q),head=el("div","gx-who-head"),said=o.pick!=null&&words(q,o.pick);
    head.append(face(p.by),el("b",null,p.by),el("span",null,when(p)));box.append(head);
    if(said)box.append(el("div","gx-who-pick",said));
    o.notes.forEach(function(n){var t=n.text;refs(t).reverse().forEach(function(r){t=t.slice(0,r.start)+r.label+t.slice(r.end);});box.append(el("div","gx-who-note",q.words?t:"\u201c"+t+"\u201d"));});
  }
  /* Typed words are the answer to a question that asks for them, and a note anywhere else. */
  function answers(p,q){return !!q.text||offer(p,q).pick!=null;}
  function deed(p,q){return has(p,q)?"Back to mine":answers(p,q)?"Use "+p.by+"\u2019s answer":"Add "+p.by+"\u2019s note";}
  function hint(p,q){return has(p,q)?"Click to go back to yours":answers(p,q)?"Click to use for this question":"Click to add this note";}
  function button(cls,text,press){var b=el("button",cls,text);b.type="button";b.addEventListener("click",press);return b;}
  /* Broadcast mode hides parts of what people wrote, so nothing of it goes out as the owner's (broadcast_mask.rs). */
  function can(p,q){return !p.masked&&host.open(q);}
  var tip=null;
  function openCard(at,p,q){tip={at:at,p:p,q:q};show(at,"gx-who-tip",function(box){facts(p,q,box);if(can(p,q))box.append(el("div","gx-who-hint",hint(p,q)));});at.setAttribute("aria-describedby","gx-who");}
  function openSheet(at,p,q){show(at,"gx-who-sheet",function(box){box.setAttribute("aria-label",p.by);facts(p,q,box);if(can(p,q))box.append(button("gx-who-go",deed(p,q),function(){use(p,q);}));});}
  /* A name at the top. */
  function choose(at,p){
    if(host.off()||p.masked){host.see(p);return;}
    if(cardFor===at){hide();return;}
    show(at,touch?"gx-who-sheet":"gx-who-menu",function(box){
      box.setAttribute("aria-label",p.by);
      [["Use all of "+p.by+"\u2019s answers",function(){hide();useAll(p);},"gx-who-go"],["See "+p.by+"\u2019s answers",function(){hide();host.see(p);},"gx-who-other"]].forEach(function(row){var b=button(touch?row[2]:"gx-who-row",row[0],row[1]);if(!touch)b.setAttribute("role","menuitem");box.append(b);});
    });
    at.setAttribute("aria-expanded","true");if(!touch&&card.firstChild)card.firstChild.focus({preventScroll:true});
  }
  document.addEventListener("pointerdown",function(e){touch=e.pointerType==="touch";if(cardFor&&!card.contains(e.target)&&!cardFor.contains(e.target)&&e.target!==shade)hide();},true);
  document.addEventListener("keydown",function(e){
    if(!cardFor)return;
    if(e.key==="Escape"){var back=cardFor,inside=card.contains(document.activeElement);e.preventDefault();e.stopPropagation();hide();if(inside)back.focus({preventScroll:true});}
    else if(card.className==="gx-who-menu"&&(e.key==="ArrowDown"||e.key==="ArrowUp")){e.preventDefault();var next=document.activeElement===card.firstChild?card.lastChild:card.firstChild;next.focus({preventScroll:true});}
    else if(card.className==="gx-who-menu"&&e.key==="Tab")hide();
  },true);
  ["scroll","resize"].forEach(function(n){addEventListener(n,function(e){if(cardFor&&card.className!=="gx-who-sheet"&&!(e.target&&e.target.nodeType===1&&card.contains(e.target)))hide();},true);});
  /* The letters at a question, and under it whose answer it shows. */
  function letter(p,q){
    var b=face(p.by,"button");b.type="button";
    b.addEventListener("click",function(e){e.stopPropagation();if(touch){openSheet(b,p,q);return;}if(can(p,q)){use(p,q);b.focus({preventScroll:true});openCard(b,p,q);}});
    b.addEventListener("pointerenter",function(e){if(e.pointerType!=="touch")openCard(b,p,q);});
    b.addEventListener("pointerleave",function(e){if(e.pointerType!=="touch"&&cardFor===b&&card.className==="gx-who-tip")hide();});
    b.addEventListener("focus",function(){if(b.matches(":focus-visible"))openCard(b,p,q);});
    b.addEventListener("blur",function(){if(cardFor===b&&card.className==="gx-who-tip")hide();});
    return{p:p,node:b};
  }
  /* The oldest first; `list` has the latest first, and who came while the page was open at its end. */
  function letters(order){
    host.questions().forEach(function(q){
      var bar=bars.filter(function(b){return b.q===q;})[0],there=order.filter(function(p){return !!offer(p,q);});
      if(!bar){
        var head=q.el.querySelector(".gx-q-heading,.gx-q-head");if(!there.length||!head)return;
        var row=el("span","gx-people"),line=el("div","gx-from");row.setAttribute("role","group");row.setAttribute("aria-label","Answers from other people");
        var tag=head.querySelector(".gx-q-tag");if(tag)tag.before(row);else head.append(row);
        line.hidden=true;q.el.append(line);bar={q:q,row:row,dots:[],line:line};bars.push(bar);
      }
      bar.dots=bar.dots.filter(function(d){if(there.indexOf(d.p)>=0)return true;if(cardFor===d.node)hide();d.node.remove();return false;});
      there.forEach(function(p){if(bar.dots.some(function(d){return d.p===p;}))return;var d=letter(p,q);bar.row.append(d.node);bar.dots.push(d);});
      bar.row.hidden=!bar.dots.length;bar.row.classList.toggle("gx-some",bar.dots.length>2);bar.row.classList.toggle("gx-many",bar.dots.length>4);
    });
  }
  letters(list.slice().reverse());
  function paint(){
    bars.forEach(function(b){
      var open=host.open(b.q),s=taken[b.q.key];
      b.dots.forEach(function(d){var on=has(d.p,b.q),o=offer(d.p,b.q),free=can(d.p,b.q);d.node.classList.toggle("gx-used",on);d.node.setAttribute("aria-pressed",on?"true":"false");d.node.toggleAttribute("aria-disabled",!free);
        d.node.setAttribute("aria-label",d.p.by+": "+(words(b.q,o.pick)||o.notes[0].text)+(free?". "+deed(d.p,b.q):""));});
      b.line.hidden=!s;b.line.textContent="";if(!s)return;
      var said=[];if(s.pick)said.push([s.pick,"answer"]);
      s.notes.forEach(function(n){if(n[0]!==s.pick&&!said.some(function(x){return x[0]===n[0];}))said.push([n[0],b.q.text?"answer":"note"]);});
      said.forEach(function(x){var one=el("span","gx-from-one");one.append(face(x[0]),el("b",null,x[0]+"\u2019s "+x[1]));b.line.append(one);});
      if(open)b.line.append(button("gx-from-back","Back to mine",function(){if(host.open(b.q))filled(function(){clear(b.q);});}));
    });
  }
  return{
    /* `raw` as at the start, `list` with who is new at its end. */
    update:function(raw,now){
      list=now;meet(raw);letters(list);paint();
      if(tip&&cardFor===tip.at&&card.className==="gx-who-tip"){if(offer(tip.p,tip.q))openCard(tip.at,tip.p,tip.q);else hide();}
    },
    /* The letters of the people `is` says so of, for what is new on the page. */
    dots:function(is){var out=[];bars.forEach(function(b){b.dots.forEach(function(d){if(is(d.p))out.push({node:d.node,q:b.q,p:d.p});});});return out;},
    face:face,tint:tint,choose:choose,useAll:useAll,paint:paint,hide:hide,
    /* The owner changed something on the page. */
    changed:function(){if(filling)return;drop();var some=false;host.questions().forEach(function(q){if(settle(q))some=true;});if(some){save();paint();}},
    /* The page's answers were just put in place, with what the draft says was taken. */
    load:function(){var kept=ghostex.__draft&&ghostex.__draft("taken");taken={};
      if(kept&&typeof kept==="object")host.questions().forEach(function(q){var s=kept[q.key];if(s&&typeof s==="object"&&Array.isArray(s.notes))taken[q.key]=JSON.parse(JSON.stringify(s));});
      host.questions().forEach(settle);tell();paint();}
  };
}
