/* Whenever you change this file, bump `KIT_REV` in `server/src/visual_pages/builtin.rs` so relayed pages from older connected computers pick up the change. */
function setup(root){
  /* A page that asks nothing and waits to be seen (SEEN_FOOTER in kit.rs): the same bar (kit/send_bar.js), whose main button says Seen where a question page's says Send, and a reply box. `bare`: the Catch up around it has Seen and Reply in its own bar, so the page leaves those two out. */
  var seen=root.hasAttribute("data-gx-seen"),bare=seen&&/[?&]gx-bar=1(&|$)/.test(location.search);
  /* Cards sent on their own (kit/send_one.js); null on a page without them. */
  var one=null;
  /* The people who answered a shared page (kit/people.js); null while nobody did, and everywhere but on the owner's page. */
  var folk=null;
  /* The list of all questions at the page's right edge (kit/question_list.js); null on a page with fewer than two. */
  var allAsked=null,clear=null,reached=-1;
  /* Holds the reader's place while the page changes (kit/steady.js). */
  var place=steadyPage();
  var used={},questions=[],options=[],exported=false;
  function hasReply(){return !!(seen&&notes&&notes.value.trim());}
  /* A draft restores only the questions it names (`partial`): one carried from an earlier version of the page (draft_carry.rs) holds just the reader's own answers, and the rest keep their Recommended picks. A saved draft names every question. */
  function collect(){var out={};questions.forEach(function(q){q.collect(out);});if(seen)out.seen=true;var t=notes&&notes.value.trim();if(t)out[notesKey]=t;return out;}
  function restore(answers,partial){questions.forEach(function(q){if(partial&&!(q.key in answers)&&!((q.key+" (note)") in answers))return;q.restore(answers);});if(notes&&(!partial||notesKey in answers))notes.value=typeof answers[notesKey]==="string"?answers[notesKey]:"";}
  function syncOptions(){options.forEach(function(o){o.sync();});emitPicks();}
  /* Before the reader touches anything: the picks the agent marked `picked`, else each question's recommended choices (one for pick one; none with `preselect="false"`), and each menu's `selected` option, so a page can be sent as it opens. */
  function prefill(){questions.forEach(function(q){q.prefill();});}
  /* CDXC:LivePages 2026-12-30 DECISION: User, on the phone, where "Send to agent" was cut off: "Let's just make it always say "Send". I think you don't need to say "Send to Agent". Just say "Send", okay? Always, everywhere." So the button that sends says Send at every width, whatever `submit` the page sets and whatever is typed, left or tried again; what goes is in its tooltip and the count. A page that asks nothing says Seen until something is typed, since that press sends nothing, and the button says Answered after the click (the answered banner's word). Supersedes the words of the 2026-12-17 DECISION (Submit, Send to agent) and "Submit the last one", "Submit the other N". */
  /* CDXC:LivePages 2026-12-28 DECISION: User, of the (i) at the left end of a Live page's bar, whose tooltip said "Marks the page seen when blank, or sends your reply to the agent and marks it seen.": "why we show this i icon here can we remove it? i feel not useful". So no Live page's bar has one, and what it said is in the main button's own tooltip, only where the button's words don't say it already. Supersedes, for Live pages, the (i) of the SessionChat 2026-10-24 DECISION in apps/desktop/src/app/native_chat/ask_card.rs. */
  function sendTip(words,left){
    if(seen)return exported?"Exports that you saw the page, with your reply if you write one":words==="Seen"?"Mark as seen":"Sends your reply and marks the page seen";
    var rest=left?left===1?"Sends the last one":"Sends the other "+left:"",blank=questions.some(function(q){return !q.el.classList.contains("gx-has-answer");})?"Questions you leave blank are "+(exported?"exported":"sent")+" as skipped":"";
    return rest&&blank?rest+". "+blank:rest||blank||words;
  }
  function syncAnswerButton(){
    if(exported){button.setAttribute("data-gx-tip",sendTip("Export answers"));return;}
    if(button.disabled)return;
    var typed=boxes().some(function(b){return !b.readOnly&&!!b.value.trim();}),text=seen&&!typed?"Seen":"Send";
    var says=sendTip(text,one&&one.left());if(label.__gxLong===text&&button.getAttribute("data-gx-tip")===says)return;
    barText(label,text);button.setAttribute("data-gx-tip",says);
    if(tipFor===button)showTip(button);
  }
  /* The reader's picks so far are kept on the host (PAGE_API's draft), so closing and reopening the page loses nothing. */
  /* Which answers are the reader's own (`mine`), for the count: a card whose answer changed while the page was open, or that opened with another answer than the page suggests. The draft keeps their keys (`touched`), so a suggested pick the reader took off and put back still counts after a reopen, and the page's Inbox row and pill count the same answers (questions.rs `question_counts_in`). */
  var listed=false;
  function answerOf(q){var out={};q.collect(out);return JSON.stringify(out);}
  /* `chose`: the reader touched the pick itself, not only a note on it. A suggested pick they took off and put back is their own; the draft keeps those keys too (kit/send_one.js `undecided`). */
  function pickOf(answer){var out=JSON.parse(answer);Object.keys(out).forEach(function(k){if(/ \(note\)$/.test(k))delete out[k];});return JSON.stringify(out);}
  function keepChosen(){if(window.ghostex&&ghostex.__saveDraft)ghostex.__saveDraft("chose",questions.filter(function(q){return q.chose;}).map(function(q){return q.key;}));}
  function opened(){var kept=ghostex.__draft&&ghostex.__draft("touched"),chosen=ghostex.__draft&&ghostex.__draft("chose");listed=Array.isArray(kept);questions.forEach(function(q){q.last=answerOf(q);q.mine=q.last!==q.suggested||listed&&kept.indexOf(q.key)>=0;q.chose=pickOf(q.last)!==pickOf(q.suggested)||Array.isArray(chosen)&&chosen.indexOf(q.key)>=0;});if(typeof tallied==="function")tallied();}
  function touched(){var more=!listed,chose=false;questions.forEach(function(q){var now=answerOf(q);if(now===q.last)return;if(!q.chose&&pickOf(now)!==pickOf(q.last))q.chose=chose=true;q.last=now;if(!q.mine)q.mine=more=true;});if(chose)keepChosen();if(more&&window.ghostex&&ghostex.__saveDraft){listed=true;ghostex.__saveDraft("touched",questions.filter(function(q){return q.mine;}).map(function(q){return q.key;}));}}
  /* A copy: the draft holds the very object kit/people.js goes on changing. */
  function takenNow(){return JSON.parse(JSON.stringify(window.ghostex&&ghostex.__draft&&ghostex.__draft("taken")||{}));}
  /* Whether an answer is the reader's own; with `on`, sets it for an answer that was put there for them. */
  function ownMark(q,on){
    if(on===undefined)return !!q.mine;
    if(questions.indexOf(q)<0)return;
    q.last=answerOf(q);q.mine=q.chose=on;listed=true;keepChosen();
    if(window.ghostex&&ghostex.__saveDraft)ghostex.__saveDraft("touched",questions.filter(function(q){return q.mine;}).map(function(q){return q.key;}));
  }
  function changed(){touched();if(row&&!button.disabled&&bar.classList.contains("gx-said"))say("");syncOptions();syncAnswerButton();if(folk)folk.changed();if(typeof tallied==="function")tallied();if(one)one.sync();if(window.ghostex&&ghostex.__saveDraft)ghostex.__saveDraft("kit",collect());if(typeof tellHost==="function")tellHost();}
  addRowChoices(root);
  var made=addCardChoices(root),orphans=[],badTies=[];
  questions=Array.prototype.map.call(root.querySelectorAll("gx-question"),function(qe,index){return question(qe,index,used,changed);});
  /* `ghostex.picks` (kit/example.js) reads these questions by name, title or tag. */
  PICKS.source={all:function(){return questions;},find:function(n){n=String(n).trim().toLowerCase();return questions.filter(function(q){return q.key.toLowerCase()===n||(!!q.tag&&q.tag.toLowerCase()===n)||(!!q.title&&q.title.toLowerCase()===n);})[0]||null;}};
  var explicit=bindOptions(questions,orphans,badTies),rowTies=bindRows(questions,changed),auto=autoTie(questions,explicit.concat(rowTies));
  var repeated=repeatedLists(questions,explicit.concat(rowTies,auto.options).map(function(o){return o.q;})),allRows=rowTies,lists=[];
  allRows.forEach(function(o){if(!lists.some(function(L){return L.q===o.q;}))lists.push(rowList(o.q,allRows.filter(function(x){return x.q===o.q;}),changed));});
  /* A row's note goes with its question's answer as "<key> · <value> (note)", the key the answers card already folds into the question's row (packages/gx-chat-core/src/transcript/page_answers.rs). */
  allRows.forEach(function(o){var q=o.q,k=q.key+" \u00b7 "+o.value+" (note)",c0=q.collect,r0=q.restore,l0=q.lock,lp0=q.lockPreview,u0=q.unlock;
    q.collect=function(out){c0(out);var t=o.note.value.trim();if(t)out[k]=t;};
    q.restore=function(a){r0(a);o.note.value=typeof a[k]==="string"?a[k]:"";};
    q.lock=function(keepEmpty){l0(keepEmpty);o.note.readOnly=true;};
    q.lockPreview=function(){lp0();o.note.readOnly=true;};
    q.unlock=function(){u0();o.note.readOnly=false;};});
  var cards=tidyCards(questions,explicit.concat(auto.options,rowTies));
  options=explicit.concat(auto.options,allRows,lists,cards);
  var empty=questions.filter(function(q){return q.isChoice&&!q.choices.length;}).map(function(q){return{question:q.key,tag:q.tag,title:q.title};});
  window.__ghostexKit={tied:explicit.length,auto:auto.report.auto,untied:auto.report.untied,rows:rowTies.length,repeated:repeated,made:made,empty:empty,orphans:orphans,badTies:badTies,loose:looseCards(root),steady:function(work){place.keep(work,{anywhere:true});}};syncOptions();
  function refoldAll(){allRows.forEach(function(o){o.refold();});lists.forEach(function(L){L.sync();});}
  if(allRows.length){
    refoldAll();addEventListener("load",refoldAll);if(document.fonts&&document.fonts.ready)document.fonts.ready.then(refoldAll);
    var foldWidth=root.clientWidth;if(window.ResizeObserver)new ResizeObserver(function(){if(root.clientWidth!==foldWidth){foldWidth=root.clientWidth;refoldAll();}}).observe(root);
    /* The keys in a list: arrows or J and K move between rows and group headers, Space or X picks, O opens or folds a long row, N writes its note; / goes to the filter of the list on screen. */
    document.addEventListener("keydown",function(e){
      var t=e.target;if(!t||!t.classList||e.metaKey||e.ctrlKey||e.altKey||e.isComposing)return;
      if(e.key==="/"&&!t.closest("input,textarea,select,[contenteditable]")){var vis=lists.filter(function(L){var r=L.range();return L.filter&&r.bottom>0&&r.top<innerHeight;})[0];if(vis){e.preventDefault();vis.filter.focus();}return;}
      var L=t.__gxList;if(!L||!(t.classList.contains("gx-row")||t.classList.contains("gx-row-group")))return;
      var s=L.stops(),i=s.indexOf(t),k=e.key;
      function go(j){if(j<0||j>=s.length)return;s.forEach(function(x){x.tabIndex=-1;});s[j].tabIndex=0;s[j].focus();}
      if(k==="ArrowDown"||k==="j"||k==="J"){e.preventDefault();go(i+1);}
      else if(k==="ArrowUp"||k==="k"||k==="K"){e.preventDefault();go(i-1);}
      else if(k===" "||k==="x"||k==="X"){e.preventDefault();t.click();}
      else if((k==="o"||k==="O")&&t.__gxRow&&(t.__gxRow.long||t.__gxRow.open)){e.preventDefault();t.__gxRow.open=!t.__gxRow.open;t.__gxRow.refold();L.sync();}
      else if((k==="n"||k==="N")&&t.__gxRow){e.preventDefault();t.__gxRow.openNote();}
    });
  }
  /* An exported page's answers name each question as well as its key (theme.rs PAGE_API, exported.rs): its tag, its text, the value and label of what was picked, and its note. */
  window.__ghostexKit.describe=function(a){a=a||{};var rows=questions.map(function(q){var v=a[q.key],r={tag:q.tag||null,question:q.title,key:q.key,value:v===undefined?null:v};
    if(q.choices.length){var lab=function(x){var c=q.choices.filter(function(c){return c.value===x;})[0];return c?c.label:x;};r.label=Array.isArray(v)?v.map(lab):v==null||v===SKIPPED?null:lab(v);}
    var n=a[q.key+" (note)"];r.note=typeof n==="string"?n:null;return r;});
    if(notes&&typeof a[notesKey]==="string")rows.push({tag:null,question:seen?"Reply about this page":"Anything else?",key:notesKey,value:a[notesKey],note:null});return rows;};
  /* "Anything else?": see the SessionChat 2026-11-04 DECISION on KIT_SCRIPT. */
  var last=questions[questions.length-1],notes=null,notesCard=null,notesTitleEl=null,notesOrigTitle=seen?"Reply about this page":"Anything else?",notesKey=seen?"reply":NOTES;
  for(var copy=2;questions.some(function(q){return q.key===notesKey||q.key+" (note)"===notesKey;});copy++)notesKey=NOTES+" ("+copy+")";
  if(!bare&&!(last&&!last.isChoice&&!last.choices.length&&OWN_NOTES.test(last.title))){
    notesCard=el("div","gx-notes");var notesHead=el("div","gx-q-head"),notesTitle=el("div","gx-q-title",notesOrigTitle);notesTitle.id="gx-notes-title";notesTitleEl=notesTitle;
    notes=el("textarea","gx-text");notes.setAttribute("aria-labelledby","gx-notes-title");notes.placeholder=seen?"Write a reply about the page, or paste images (optional)":"Write anything more, or paste images (optional)";notes.__gxThumbs=true;
    notes.addEventListener("input",changed);notesHead.append(notesTitle);notesCard.append(notesHead,notes);
  }else if(last&&last.text)last.el.setAttribute("data-gx-own-notes","");
  var ownNotes=!notes&&last&&!last.isChoice&&!last.choices.length&&OWN_NOTES.test(last.title)&&last.text?last.el.querySelector("textarea.gx-text"):null;
  var notesTarget=notes||ownNotes;
  var bar=el("div","gx-send"),button=el("button","gx-send-button"),label=el("span"),status=el("span","gx-send-status"),sendCount=el("span","gx-send-count");
  [[sendCount,"count"],[status,"status"],[button,"send"]].forEach(function(i){i[0].setAttribute("data-gx-item",i[1]);});
  var panels=el("div");
  var mac=/Mac|iPhone|iPad/.test(navigator.platform||"");
  /* The shortcuts show in the kit's tooltip as key caps, the keys this platform uses, not on the buttons. */
  button.setAttribute("data-gx-tip",seen?"Mark as seen":"Send");button.setAttribute("data-gx-tip-keys",mac?"⌘ Enter":"Ctrl Enter");
  var askChanges=el("button","gx-ask-changes","Ask for changes");askChanges.type="button";askChanges.setAttribute("data-gx-item","ask");
  askChanges.setAttribute("data-gx-tip","The agent changes this page and sends it to you again.");
  /* CDXC:LivePages 2026-12-30 DECISION: User (Q3852, Q3853): "write notes" goes in the split button's menu on desktop and the bottom ⋯ menu on phone; whatever is typed in it goes straight into "Anything else?" at the end of the page. Desktop shows a reply-box-style floating composer; phone shows a 3-line floating text box above the Send button bar. */
  var writeNotes=el("button","gx-write-notes","Write notes");writeNotes.type="button";writeNotes.setAttribute("data-gx-item","notes");
  writeNotes.setAttribute("data-gx-tip",seen?"Added to Reply about this page at the end.":"Added to Anything else at the end of the page.");
  var notesDrawer=el("div","gx-notes-drawer"),notesInput=el("textarea","gx-notes-input gx-text"),notesTopClose=el("button","gx-notes-x"),notesFoot=el("div","gx-notes-foot"),notesHint=el("span","gx-notes-hint"),notesClose=el("button","gx-notes-close"),notesAttach=el("button","gx-notes-attach"),notesMic=el("button","gx-notes-mic"),notesDone=el("button","gx-notes-done");
  notesDrawer.id="gx-notes-drawer";notesDrawer.hidden=true;notesDrawer.setAttribute("role","dialog");notesDrawer.setAttribute("aria-label","Write notes");
  notesInput.setAttribute("aria-label","Write notes");notesInput.placeholder=seen?"Write a reply about the page, or paste images\u2026":"Write notes for Anything else, or paste images\u2026";
  function drawerIcon(btn,words,path){btn.type="button";btn.setAttribute("aria-label",words);btn.setAttribute("data-gx-tip",words);btn.innerHTML='<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">'+path+'</svg>';}
  drawerIcon(notesTopClose,"Close",'<path d="M18 6 6 18"/><path d="m6 6 12 12"/>');
  drawerIcon(notesClose,"Close",'<path d="M18 6 6 18"/><path d="m6 6 12 12"/>');notesClose.setAttribute("data-gx-tip-keys","Esc");
  notesAttach.type="button";notesAttach.innerHTML=CLIP_ICON;notesAttach.setAttribute("aria-label","Attach images");notesAttach.setAttribute("data-gx-tip","Attach images");
  notesMic.type="button";notesMic.hidden=true;
  drawerIcon(notesDone,"Done",'<path d="M5 12l5 5L20 7"/>');notesDone.setAttribute("data-gx-tip",seen?"Done \u00b7 saved in Reply about this page":"Done \u00b7 saved in Anything else");
  notesFoot.append(notesClose,notesHint,notesAttach,notesMic,notesDone);
  notesDrawer.append(notesTopClose,notesInput,notesFoot);
  richBox(notesInput);
  var syncingNotes=false;
  function syncNotesHint(text,error){
    if(text!=null){notesHint.textContent=text;notesHint.classList.toggle("gx-error",!!error);return;}
    notesHint.classList.remove("gx-error");
    var has=!!(notesTarget&&notesTarget.value.trim());
    notesHint.textContent=has?(seen?"Saved to Reply about this page":"Saved to Anything else"):(seen?"Goes to Reply about this page":"Goes to Anything else");
  }
  function pullNotesFromTarget(){
    if(!notesTarget||syncingNotes)return;
    syncingNotes=true;
    try{if(notesInput.value!==notesTarget.value){notesInput.value=notesTarget.value;renderBox(notesInput);}syncNotesHint();}
    finally{syncingNotes=false;}
  }
  if(notesTarget){
    notesInput.addEventListener("input",function(){
      if(syncingNotes||notesTarget.readOnly)return;
      syncingNotes=true;
      try{notesTarget.value=notesInput.value;edited(notesTarget);pills(notesInput);syncNotesHint();}
      finally{syncingNotes=false;}
    });
    notesTarget.addEventListener("input",pullNotesFromTarget);
  }
  function notifyNotesHost(open){
    if(window.ReactNativeWebView)try{window.ReactNativeWebView.postMessage(JSON.stringify({type:"notesBox",open:!!open}));}catch(x){}
  }
  function hideNotesDrawer(){
    if(!notesDrawer||notesDrawer.hidden)return;
    if(dictStopFor)dictStopFor(notesInput);
    notesDrawer.hidden=true;
    document.documentElement.removeAttribute("data-gx-notes-open");
    notifyNotesHost(false);
  }
  function openNotesDrawer(toggle){
    if(!notesTarget||notesTarget.readOnly||button.disabled||window.__gxReadOnly||previewState)return false;
    if(toggle&&!notesDrawer.hidden){hideNotesDrawer();return false;}
    hideChangeDrawer();
    pullNotesFromTarget();
    notesDrawer.hidden=false;
    document.documentElement.setAttribute("data-gx-notes-open","");
    notifyNotesHost(true);
    notesInput.focus();
    return true;
  }
  window.__ghostexKit.notesBox=function(action){
    if(action==="close")hideNotesDrawer();
    else if(action==="open")openNotesDrawer(false);
    else if(action==="toggle")openNotesDrawer(true);
  };
  writeNotes.addEventListener("click",function(){openNotesDrawer(true);});
  notesClose.addEventListener("click",hideNotesDrawer);
  notesTopClose.addEventListener("click",hideNotesDrawer);
  notesDone.addEventListener("click",hideNotesDrawer);
  notesDrawer.addEventListener("keydown",function(e){
    if(notesDrawer.hidden)return;
    if(e.key==="Enter"&&(e.ctrlKey||e.metaKey)&&!e.shiftKey&&!e.altKey&&!e.isComposing){e.preventDefault();e.stopPropagation();pressSend();}
  });
  document.addEventListener("keydown",function(e){
    if(!notesDrawer.hidden&&e.key==="Escape"&&!e.defaultPrevented){e.preventDefault();e.stopPropagation();hideNotesDrawer();}
  });
  var changeDrawer=el("div","gx-change-drawer"),changeInput=el("textarea","gx-change-input"),changeFoot=el("div","gx-change-foot"),changeHint=el("span","gx-change-hint"),changeCancel=el("button","gx-change-cancel"),changeSend=el("button","gx-change-send");
  changeDrawer.id="gx-change-drawer";changeDrawer.hidden=true;changeDrawer.setAttribute("role","dialog");changeDrawer.setAttribute("aria-label","Ask for changes");changeInput.setAttribute("aria-label","What should change?");changeHint.setAttribute("role","alert");
  function changeIcon(button,words,path){button.type="button";button.setAttribute("aria-label",words);button.setAttribute("data-gx-tip",words);button.innerHTML='<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">'+path+'</svg>';}
  changeIcon(changeCancel,"Close",'<path d="M18 6 6 18"/><path d="m6 6 12 12"/>');changeCancel.setAttribute("data-gx-tip-keys","Esc");
  changeIcon(changeSend,"Send",'<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>');changeSend.setAttribute("data-gx-tip-keys",mac?"\u2318 Enter":"Ctrl Enter");
  changeFoot.append(changeCancel,changeHint,changeSend);changeDrawer.append(changeInput,changeFoot);
  function syncChangeDrawer(){
    var t=window.ghostex&&ghostex.target;
    changeInput.placeholder="What should change?"+(t&&t.hint?" "+t.hint.charAt(0).toUpperCase()+t.hint.slice(1):"");
    if(!changeHint.classList.contains("gx-error"))changeHint.textContent="";
    var closed=!!(t&&t.canAskForChanges===false);
    changeSend.disabled=closed||!changeInput.value.trim();
  }
  /* While the box is open, the app's under the page or this one over it, the button in the corner is away. */
  function syncAsking(){var html=document.documentElement,on=!changeDrawer.hidden?"page":hostOpen?"app":"";if(on)html.setAttribute("data-gx-asking",on);else html.removeAttribute("data-gx-asking");}
  function hideChangeDrawer(){if(changeDrawer){changeDrawer.hidden=true;syncAsking();}}
  /* CDXC:LivePages 2026-12-24 DECISION: User: "in the ask for changes box for live pages please allow me to use all the tags and paste images/files like we can in the actual chat box". An app that offers `__ghostexHostChangeBox` shows its own chat box under the page instead of this drawer (apps/desktop/src/app/page_change_box.rs, the phone's PageSheet), so the tags, pictures and files are the chat's own and the page never sees them. The page only says the box was asked for and brings the reader's answers so far, again on each change while it may be open, since Send closes the page without asking it anything. A browser tab and a shared page keep this drawer. */
  var hostOpen=false,hostOff=false,hostTimer=0;
  /* The web app shows the page in a frame, so the two talk by messages; it says in the address that it has a box (apps/gpui-web/www/src/catch-up-page.js). */
  if(window.parent!==window&&/[?&]gx-change-box=1(&|$)/.test(location.search)&&!window.__ghostexHostChangeBox){
    window.__ghostexHostChangeBox=function(message){window.parent.postMessage({type:"ghostexPageChangeBox",message:message},ghostex.__frameOrigin());return true;};
    addEventListener("message",function(e){if(e.source===window.parent&&e.data&&e.data.type==="ghostexChangeBox")window.__ghostexKit.changeBox(String(e.data.state));});
  }
  function hostBox(type,more){
    var host=window.__ghostexHostChangeBox,taken=true;
    if(typeof host!=="function"||hostOff||exported||!window.ghostex||ghostex.shared)return false;
    withPictures(function(pictures){
      var collected=collect();
      try{taken=host(JSON.stringify(Object.assign({type:type,path:location.pathname,title:document.title,answers:{draft:ghostex.__draftWith(collected),pickedSoFar:pickedSoFar(collected),images:pictures.length?pictures:undefined}},more||{})))===true;}catch(e){taken=false;}
    });
    return taken;
  }
  /* The app drops these while its box is closed. */
  function tellHost(){if(typeof window.__ghostexHostChangeBox!=="function"||hostOff||hostTimer||button.disabled)return;hostTimer=setTimeout(function(){hostTimer=0;hostBox("askChangesAnswers");},120);}
  document.addEventListener("input",tellHost);document.addEventListener("change",tellHost);
  function pickedSoFar(collected){
    var picked={};
    questions.forEach(function(q){
      var v=collected[q.key];
      /* A picture still being saved into an empty box has not marked its question answered yet. */
      if(!q.el.classList.contains("gx-has-answer")&&!(typeof v==="string"&&/\[Image #\d+\]\(/.test(v)&&savingImages.some(function(b){return q.el.contains(b.area);})))return;
      if(v==null||v===SKIPPED||(Array.isArray(v)&&!v.length))return;
      picked[q.tag||q.key]=v;
    });
    return picked;
  }
  function typingElsewhere(){var a=document.activeElement;return !!a&&a!==changeInput&&a.matches(".gx-box:not([contenteditable=false]),textarea:not([readonly]),input:not([type=checkbox],[type=radio],[type=button],[type=submit])");}
  function openChangeBox(pressed,byItself){
    if(button.disabled||exported||(window.ghostex&&(ghostex.shared||ghostex.answered||ghostex.withdrawn))||window.__gxReadOnly)return false;
    hideNotesDrawer();
    changeHint.classList.remove("gx-error");
    if(hostBox("askChanges",{toggle:!!pressed})){hideChangeDrawer();return false;}
    syncChangeDrawer();
    if(window.ghostex&&ghostex.__refresh)ghostex.__refresh();
    changeDrawer.hidden=false;syncAsking();
    /* A request that failed opens the box by itself, which must not take the keyboard from someone typing. */
    if(!byItself||!typingElsewhere())changeInput.focus({preventScroll:true});
    return true;
  }
  window.__ghostexKit.openChangeBox=function(){return openChangeBox(false);};
  /* An Android web view may add the app's hook only after this page has set itself up, when a page with unsent words has already opened its own drawer: the hook says it is here, and the app's box takes over. */
  addEventListener("ghostexHostChangeBox",function(){if(!changeDrawer.hidden)openChangeBox(false);});
  /* What the app says of its box (`ChangeBoxState` in apps/desktop/src/app/page_change_box.rs). */
  window.__ghostexKit.changeBox=function(state){
    hostOpen=state==="open";syncAsking();
    if(state==="asked"){showAsked();if(window.ghostex&&ghostex.__flush)ghostex.__flush();}
    else if(state==="cancelled"){unsentShown=0;if(window.ghostex&&ghostex.dropUnsentChange)ghostex.dropUnsentChange();}
    else if(state==="unavailable"){hostOff=true;openChangeBox(false);}
    else if(state==="notSent"){if(asked)showUnsent("","");}
  };
  document.addEventListener("gx-page-meta",function(){if(!changeDrawer.hidden)syncChangeDrawer();});
  changeInput.addEventListener("input",function(){changeHint.classList.remove("gx-error");syncChangeDrawer();});
  askChanges.addEventListener("click",function(){
    if(!changeDrawer.hidden){hideChangeDrawer();return;}
    openChangeBox(true);
  });
  changeCancel.addEventListener("click",function(){hideChangeDrawer();unsentShown=0;if(window.ghostex&&ghostex.dropUnsentChange)ghostex.dropUnsentChange();if(askChanges.offsetParent)askChanges.focus();});
  /* CDXC:LivePages 2026-12-24 DECISION: User: "when I ask for a change on a live page and then click Send, I wanted to optimistically update and just close the live page instantly ... it has to literally instantly close as soon as I click Send to Agent or I do Command-Enter on the "Ask for a change" box". The press is all the reader waits for: the app that shows the page takes the request and closes it (PAGE_API's requestChanges), and where nothing closes the page (a browser tab) it says "Changes requested" at once. A request that can't be sent opens the box again with the words and the reason. */
  var asked=false,handedNote="";
  function showAsked(){asked=true;hideChangeDrawer();button.disabled=askChanges.disabled=true;say("Changes requested","Changes requested");}
  function showUnsent(note,why){
    asked=false;changeInput.disabled=changeCancel.disabled=button.disabled=askChanges.disabled=false;syncAnswerButton();say("");
    if(note){
      var cur=changeInput.value.trim();
      if(!cur)changeInput.value=note;
      else if(document.activeElement!==changeInput&&cur.indexOf(note)<0)changeInput.value=note.indexOf(cur)>=0?note:cur+"\n\n"+note;
    }
    if(openChangeBox(false,true)&&why){changeHint.classList.add("gx-error");changeHint.textContent="Not sent: "+why;}
  }
  function submitChangeRequest(){
    var text=changeInput.value.trim();
    if(!text||changeSend.disabled||!window.ghostex||!ghostex.requestChanges||!pressed())return;
    changeSend.disabled=changeCancel.disabled=changeInput.disabled=true;
    showAsked();
    withPictures(function(pictures){
      var collected=collect(),picked=pickedSoFar(collected);
      stillPressed();
      var sent=ghostex.requestChanges(text,collected,picked,pictures,function(why){say(why,"Not sent yet",why,true);});
      sent.then(function(res){handedNote=res&&res.handedOff?text:"";changeInput.value="";changeInput.disabled=changeCancel.disabled=false;say("Changes requested","Changes requested");},function(err){showUnsent(text,err&&err.message||"Ghostex did not take it.");});
    });
  }
  changeSend.addEventListener("click",submitChangeRequest);
  /* Stopped here, or the page's own Cmd/Ctrl+Enter would act on it as well. That one also sends the change while this box is open, wherever the focus is, and never the answers. */
  changeDrawer.addEventListener("keydown",function(e){
    if(changeDrawer.hidden)return;
    if(e.key==="Enter"&&(e.ctrlKey||e.metaKey)&&!e.shiftKey&&!e.altKey&&!e.isComposing){e.preventDefault();e.stopPropagation();submitChangeRequest();}
    else if(e.key==="Escape"){e.preventDefault();e.stopPropagation();hideChangeDrawer();}
  });
  /* Words that never reached the agent (change_send.rs), found when the page opens or while it is open. Without a reason the reader took them back themselves (held.rs). */
  function syncUnsent(){
    var words=window.ghostex&&ghostex.changeUnsent;
    if(window.ghostex&&ghostex.changeRequest)handedNote="";
    if(words&&words.note&&words.at!==unsentShown&&!ghostex.changeRequest){unsentShown=words.at;showUnsent(words.note,words.reason==null?"Ghostex could not send it.":words.reason);}
    else if(asked&&!changeInput.disabled&&window.ghostex&&!ghostex.changePending&&!ghostex.changeRequest){
      /* An app that keeps the page open took the request and never got it through. */
      if(handedNote){var note=handedNote;handedNote="";showUnsent(note,"Ghostex could not send it.");return;}
      asked=false;button.disabled=askChanges.disabled=false;syncAnswerButton();say("");}
  }
  var unsentShown=0;
  document.addEventListener("gx-page-meta",syncUnsent);
  document.addEventListener("gx-unsent-change",function(){unsentShown=0;syncUnsent();});
  /* Only the reader's own press sends (`pressed`, theme.rs), never a script's click on these buttons. `stillPressed` carries a press over the wait it started, and is the app's own press for its keys and its drawn bar. */
  function pressed(){return !window.ghostex||!ghostex.__pressed||ghostex.__pressed();}
  function stillPressed(){if(window.ghostex&&ghostex.__press)ghostex.__press();}
  var canShowAskChanges=!(window.ghostex&&(ghostex.exported||ghostex.shared))&&!window.__gxReadOnly;
  var canShowWriteNotes=!!notesTarget&&!window.__gxReadOnly;
  button.type="button";button.append(label);button.hidden=bare;bar.append(sendCount,status);if(canShowAskChanges)bar.append(askChanges);if(canShowWriteNotes)bar.append(writeNotes);bar.append(button);if(notesCard)root.append(notesCard);
  document.body.append(changeDrawer,notesDrawer);barText(label,seen?"Seen":"Send");
  var row=root.__gxRow=sendBar(root,bar,button,label,sendCount,status,panels);
  /* `long` is what the bar says instead of the count, `short` its few words for a tight row, `full` the whole sentence, shown under the row. */
  function say(long,short,full,error){row.say(long,short,full,error);}
  var dictStop=null,dictStopFor=null;
  function lock(){place.keep(lockAll,{anywhere:true});}
  /* A page's copy online keeps the answers itself while the computer they go to is off (theme.rs `arrived`). */
  function sayWhere(){say(ghostex.kept||(one&&one.left()!=null?"All "+questions.length+" sent":"The agent has your answers"),"");}
  function lockAll(){if(dictStop)dictStop();hideChangeDrawer();hideNotesDrawer();questions.forEach(function(q){q.lock();});var replied=hasReply();if(notes){notes.readOnly=true;notesCard.hidden=!notes.value.trim();}syncOptions();allPills();button.disabled=true;if(folk){folk.hide();folk.paint();}askChanges.remove();writeNotes.remove();changeDrawer.remove();notesDrawer.remove();barText(label,seen?"Seen":"Answered");button.removeAttribute("data-gx-tip");button.removeAttribute("data-gx-tip-keys");if(seen)say(replied?"Sent to the agent and marked seen":"Marked seen",replied?"Sent":"Seen");else sayWhere();if(row)row.close();if(one)one.close();}
  function reviewOnly(){
    hideChangeDrawer();
    hideNotesDrawer();
    questions.forEach(function(q){q.lock(true);});
    if(notes)notes.readOnly=true;
    syncOptions();allPills();
    button.disabled=askChanges.disabled=writeNotes.disabled=true;
    askChanges.remove();
    writeNotes.remove();
    button.removeAttribute("data-gx-tip");
    if(row)row.close();
    if(one)one.close();
  }
  function onTheirWay(){say("Your answers are saved and on their way","On their way");}
  function showDelivery(){
    var failure=ghostex.deliveryFailure&&ghostex.deliveryFailure("owner");
    if(!failure){if(ghostex.deliveryPending)onTheirWay();return;}
    say("Not sent yet",null,failure+" Your answers are saved.",true);
    barText(label,"Send");button.setAttribute("data-gx-tip","Sends your answers again");button.disabled=false;
    button.onclick=function(){
      button.disabled=true;
      ghostex.retryDelivery("owner").then(function(){
        button.onclick=null;lock();onTheirWay();
      },function(error){button.disabled=false;say("Not sent yet",null,error.message,true);});
    };
  }
  /* CDXC:SessionChat 2026-12-15 DECISION: User, shown the always-on pill at the window's bottom right next to the count inside the send bar, picked "B. Move it into the send bar" (Q1642), superseding the 2026-11-11 ("show number of questions answered so far in bottom right corner always") and 2026-11-15 ("Always show") decisions. The count ("3 of 10 answered", or "1 answered · 9 suggested" while some picks are only the page's) opens the send bar; a question counts as answered when it has a pick or typed text (`gx-has-answer`), and the count turns green once the reader has answered all. */
  /* The user's one-bar rule (2026-12-16: "should be just 1") and where that bar sits are in the 2026-12-23 DECISION of kit/send_bar.js; a list's "3 of 5 picked" shows in its question's card, never in a bar of its own (the 2026-11-20 DECISION on `bindRows`). */
  if(questions.length&&!seen){
    /* CDXC:SessionChat 2026-12-23 DECISION: User, asked what the count should say after they touch one card of a page that opened with 22 suggested picks, picked "1 answered, 21 suggested" (Q2405) over keeping "22 of 22 answered": a card counts as answered only once the reader touched it, and the rest stay "suggested". Supersedes the part of the 2026-12-15 decision (Q1610) that counted every pick as answered after the first change; a page nobody touched still reads "22 suggested" (or "20 of 22 suggested"), and the count turns green only once the reader has answered every question. The total is named only while a question is still blank; the short form is the reader's own answers of all. */
    /* CDXC:SessionChat 2026-12-24 DECISION: User, of a page that read "8/8" when every pick was still the suggested one: "we should just say the ones I changed/replied to or the ones I kept on their suggested pick but went to something after them and did a pick/ comment there." So a suggested pick above the last card the reader touched counts as answered too; the ones below it stay "suggested". Extends Q2405 above. questions.rs `question_counts_in` counts the same for the Inbox row. */
    /* A page that takes no answers any more: what stands in it is given, none of it suggested. */
    var over=function(){return !!previewState||button.disabled&&!exported||!!(window.ghostex&&(ghostex.answered||ghostex.withdrawn));};
    /* A visitor's own answers are still being fetched (theme.rs `sharedReceipt`). */
    var waiting=function(){return !!(window.ghostex&&ghostex.answersComing&&!ghostex.answered);};
    document.addEventListener("gx-answers-known",function(){tallied();});
    var countText=function(mine,rest){var N=questions.length,all=mine+rest===N;if(!rest)return mine+" of "+N+" answered";if(!mine)return all?rest+" suggested":rest+" of "+N+" suggested";return mine+(all?"":" of "+N)+" answered \u00b7 "+rest+" suggested";};
    var tallied=function(){reached=-1;questions.forEach(function(q,i){if(q.mine)reached=i;});if(allAsked)allAsked.sync();if(clear)clear.sync();if(waiting()){barText(sendCount,"");sendCount.classList.remove("gx-all");return;}var sent=one&&one.count();if(sent){barText(sendCount,sent.long,sent.short);sendCount.classList.toggle("gx-all",sent.all);return;}/* A card that waits for its Live page is not answered (kit/send_one.js). */var open=one&&!over()?one.waiting():[],given=questions.filter(function(q){return q.el.classList.contains("gx-has-answer")&&open.indexOf(q.key)<0;}),mine=over()?given.length:given.filter(function(q){return questions.indexOf(q)<=reached;}).length;barText(sendCount,countText(mine,given.length-mine),mine+"/"+questions.length);sendCount.classList.toggle("gx-all",mine===questions.length);};
    clear=clearPicks({questions:questions,closed:function(){return over()||!!window.__gxReadOnly;},changed:function(){allPills();changed();},mine:ownMark,
      open:function(q){return !over()&&!waiting()&&!window.__gxReadOnly&&!(one&&one.isSent(q));},
      taken:takenNow,retake:function(records){
        if(!folk||!Object.keys(records).length)return;
        /* What was taken for other questions since stays, and so do the notes this question has now. */
        var now=takenNow();Object.keys(records).forEach(function(k){if(now[k])records[k].notes=now[k].notes;now[k]=records[k];});
        ghostex.__saveDraft("taken",now);folk.load();
      }});
    if(clear.any){var room=notesCard||last&&last.text&&last.el;if(room)room.append(clear.under());}
    if(questions.length>1||clear.any)allAsked=questionList(questions,{place:place,count:sendCount,panels:panels,foot:clear.any?clear.foot:null,
      suggested:function(q){return questions.indexOf(q)>reached;},sent:function(q){return !previewState&&!!(one&&one.isSent(q));},closed:over,waiting:waiting,went:stepTo});
    tallied();
    new MutationObserver(tallied).observe(root,{subtree:true,attributes:true,attributeFilter:["class"]});
  }
  /* The boxes the reader types in, drawn over the kit's textareas (richBox). */
  boxes().forEach(richBox);
  function boxes(){return Array.prototype.slice.call(root.querySelectorAll("textarea.gx-note,textarea.gx-text"));}
  function edited(area){fire(area);}
  /* Redraws a box from its text (unless the box itself just wrote it), and the "Anything else?" box's thumbnails under it. */
  function pills(area){
    if(area.__gxBox){if(area.__gxQuiet)boxState(area);else renderBox(area);}
    if(!area.__gxThumbs)return;
    var row=area.__gxPills;if(!row){row=el("div","gx-pills gx-thumbs");(area.__gxBox||area).after(row);area.__gxPills=row;}
    var found=imageRefs(area.value),sig=found.map(function(r){return r.start+":"+r.source;}).join("\n")+(area.readOnly?"|locked":"");
    if(row.__gxSig!==sig){row.__gxSig=sig;row.textContent="";
      found.forEach(function(r){
        var thumb=el("span","gx-thumb"),img=el("img");img.alt=r.label;thumb.setAttribute("data-path",r.path);thumb.setAttribute("data-gx-tip",r.label+": "+r.path);
        function put(src){img.src=src;thumb.prepend(img);}
        if(shown[r.path])put(shown[r.path]);else imageFor(r.path).then(put,function(){thumb.remove();row.hidden=!row.querySelector(".gx-thumb")||area.hidden;});
        if(!area.readOnly){var x=el("button","gx-pill-x","\u00d7");x.type="button";x.setAttribute("aria-label","Remove "+r.label);x.addEventListener("click",function(){finishWord(area.__gxBox);var v=area.value,s=r.start,e=r.end;if(v.slice(s,e)!==r.source)return;if(s>0&&v.charAt(s-1)===" ")s--;else if(v.charAt(e)===" ")e++;area.value=v.slice(0,s)+v.slice(e);edited(area);});thumb.append(x);}
        row.append(thumb);
      });}
    row.hidden=!row.querySelector(".gx-thumb")||area.hidden;
  }
  function allPills(){boxes().forEach(pills);}
  var previewState=null,outsideBar=null,outsideBanner=null;
  var BACK_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m15 18-6-6 6-6"/></svg>';
  /* Who answered the share link: `every` answer's name, and in `list` the latest of each person, the newest first. */
  function answerers(){
    var raw=ghostex.outsideAnswers,byName={},list=[],every=raw.filter(function(item){return item&&typeof item==="object";}).map(function(item){return{by:String(item.by||"Visitor").trim()||"Visitor"};});
    for(var i=raw.length-1;i>=0;i--){
      var item=raw[i];if(!item||typeof item!=="object")continue;
      var who=String(item.by||"Visitor").trim()||"Visitor";
      var key=who.toLowerCase();
      if(byName[key])continue;
      byName[key]=true;
      list.push({masked:item.masked===true,by:who,deliveryId:item.deliveryId,answeredAt:item.answeredAt||"",answers:item.answers&&typeof item.answers==="object"?item.answers:{}});
    }
    return{every:every,list:list};
  }
  var peopleCame=null;
  function setupOutsideAnswers(){
    if(!window.ghostex||ghostex.shared||ghostex.exported||outsideBar)return;
    var here=answerers(),every=here.every,list=here.list,chips=[];
    if(!list.length)return;
    outsideBar=el("div","gx-outside-bar");
    /* "Anything else?" takes someone's words like a question that is only a note. */
    var spots=questions.concat(notes&&!seen?[{words:true,el:notesCard,key:notesKey,choices:[],collect:function(out){var t=notes.value.trim();if(t)out[notesKey]=t;},restore:function(a){notes.value=typeof a[notesKey]==="string"?a[notesKey]:"";}}]:[]);
    function closed(){return exported||!!ghostex.answered||!!ghostex.withdrawn||!!window.__gxReadOnly||button.disabled;}
    folk=people(every,list,{
      questions:function(){return spots;},off:closed,
      open:function(q){return !closed()&&!previewState&&!(one&&q.title!=null&&one.isSent(q));},
      answer:answerOf,
      mine:ownMark,
      changed:function(){allPills();changed();},
      everything:collect,restore:function(all){restore(all);},see:enterPreview
    });
    outsideBar.setAttribute("role","region");
    outsideBar.setAttribute("aria-label","Shared link answers");
    function renderBar(){
      outsideBar.textContent="";
      if(previewState){
        var viewing=el("span","gx-outside-viewing");
        folk.tint(viewing,previewState.entry.by);viewing.append(folk.face(previewState.entry.by),el("span",null,previewState.entry.by+"'s answers"));
        var back=el("button","gx-outside-back");
        back.type="button";
        back.innerHTML=BACK_ICON;
        back.append(el("span",null,"Back"));
        back.setAttribute("data-gx-tip","Back to your page");
        back.addEventListener("click",exitPreview);
        outsideBar.append(viewing,back);
      }else{
        chips=[];list.forEach(addChip);
      }
      markNew();
    }
    function addChip(entry){
      var chip=el("button","gx-outside-chip");
      chip.type="button";
      chip.setAttribute("aria-label",entry.by+"'s answers");
      if(!closed()&&!entry.masked){chip.setAttribute("aria-haspopup","menu");chip.setAttribute("aria-expanded","false");}
      folk.tint(chip,entry.by);chip.append(folk.face(entry.by),el("span",null,entry.by));
      chip.addEventListener("click",function(){folk.choose(chip,entry);});
      outsideBar.append(chip);chips.push({entry:entry,node:chip});
    }
    /* Answers the user has not seen are marked where they stand, until a moment after they were (theme.rs `seePeople`). */
    var fresh=[],calmed=0;
    function markNew(){
      chips.concat(folk.dots(function(){return true;}).map(function(d){return{entry:d.p,node:d.node};})).forEach(function(c){c.node.toggleAttribute("data-gx-new",fresh.indexOf(c.entry)>=0);});
      if(outsideBanner)outsideBanner.toggleAttribute("data-gx-new",!!previewState&&fresh.indexOf(previewState.entry)>=0);
    }
    function noteNew(since,came){
      list.forEach(function(entry){
        var at=Date.parse(entry.answeredAt);
        if((came.indexOf(entry)>=0||since&&at>=since)&&fresh.indexOf(entry)<0)fresh.push(entry);
      });
      clearTimeout(calmed);markNew();
    }
    document.addEventListener("gx-people-seen",function(){clearTimeout(calmed);calmed=setTimeout(function(){fresh=[];markNew();},8000);});
    /* The notice in the app was clicked: one person's answers open whole, of several the first question they answered comes into view. */
    function showNew(){
      if(!ghostex.__showsNew||!fresh.length)return;
      ghostex.__shownNew();
      if(fresh.length===1){enterPreview(fresh[0]);var bn=outsideBanner&&outsideBanner.getBoundingClientRect();if(bn&&(bn.top<0||bn.bottom>innerHeight))outsideBanner.scrollIntoView({block:"start"});return;}
      if(previewState)exitPreview();
      var first=folk.dots(function(p){return fresh.indexOf(p)>=0;}).sort(function(a,b){return a.node.compareDocumentPosition(b.node)&4?-1:1;})[0];
      if(first)first.q.el.scrollIntoView({block:"center"});else scrollTo(0,0);
    }
    /* Someone answered, or changed their answer, while the page is open. The entries stay the same objects, so what hangs on them (a letter under the pointer, an open menu, the answers in view) stays too. */
    peopleCame=function(since){
      var now=answerers(),came=[],seenOne=previewState&&previewState.entry,again=false;
      function find(all,by){return all.filter(function(e){return e.by.toLowerCase()===by.toLowerCase();})[0];}
      var gone=list.filter(function(entry){return entry!==seenOne&&!find(now.list,entry.by);});
      now.list.slice().reverse().forEach(function(next){
        var own=find(list,next.by);
        if(!own){list.push(next);came.push(next);return;}
        if(own.answeredAt===next.answeredAt&&own.deliveryId===next.deliveryId&&own.masked===next.masked)return;
        Object.assign(own,next);came.push(own);again=again||own===seenOne;
      });
      if(came.length||gone.length){
        list=list.filter(function(entry){return gone.indexOf(entry)<0;});fresh=fresh.filter(function(entry){return gone.indexOf(entry)<0;});
        place.keep(function(){
          folk.update(now.every,list);
          if(previewState){if(again)showPreview(seenOne);return;}
          chips=chips.filter(function(c){if(gone.indexOf(c.entry)<0)return true;c.node.remove();return false;});
          list.forEach(function(entry){if(!chips.some(function(c){return c.entry===entry;}))addChip(entry);});
        },{anywhere:true,still:true});
      }
      noteNew(since,came);showNew();
    };
    function setPreviewHidden(node,hide){
      if(!node)return;
      if(hide)node.setAttribute("data-gx-preview-hidden","1");
      else node.removeAttribute("data-gx-preview-hidden");
    }
    function enterPreview(entry){place.keep(function(){showPreview(entry);},{anywhere:true,still:true});}
    function showPreview(entry){
      folk.hide();
      hideNotesDrawer();
      if(dictStop)dictStop();
      if(!previewState){
        previewState={
          ownerAnswered:!!ghostex.answered,
          ownerAnswers:ghostex.answered?(ghostex.answers||{}):collect(),
          entry:entry
        };
      }else{
        previewState.entry=entry;
      }
      if(ghostex.__setPreview)ghostex.__setPreview(true);
      if(one)one.preview(true);
      restore(entry.answers||{});
      questions.forEach(function(q){q.lockPreview();});
      if(notes){
        notes.readOnly=true;
        if(notesTitleEl)notesTitleEl.textContent=entry.by+"'s note";
        if(notesCard){notesCard.hidden=!notes.value.trim();notesCard.classList.add("gx-outside-preview");}
      }
      setPreviewHidden(bar,true);
      setPreviewHidden(document.getElementById("gx-answered"),true);
      if(!outsideBanner){
        outsideBanner=el("div","gx-outside-banner");
        outsideBanner.setAttribute("role","status");
      }
      var when="";
      try{var at=entry.answeredAt?new Date(entry.answeredAt):null;when=at?" on "+at.toLocaleDateString()+", "+__gxClock(at):"";}catch(e){}
      outsideBanner.textContent="";folk.tint(outsideBanner,entry.by);outsideBanner.append(folk.face(entry.by));
      outsideBanner.append(el("span",null,"Viewing "+entry.by+"'s answers (read-only) \u00b7 submitted via share link"+when+". Press Back to return to your page."));
      var failure=entry.deliveryId&&ghostex.deliveryFailure&&ghostex.deliveryFailure(entry.deliveryId);
      if(failure){
        var reason=el("span",null,failure+" The answers are saved.");
        var again=el("button","gx-outside-back","Send again");again.type="button";
        again.addEventListener("click",function(){
          again.disabled=true;
          ghostex.retryDelivery(entry.deliveryId).then(function(){
            reason.textContent="The saved answers are on their way.";again.remove();
          },function(error){again.disabled=false;reason.textContent=error.message;});
        });
        outsideBanner.append(reason,again);
      }
      if(!closed()&&!entry.masked){
        var all=el("button","gx-outside-back","Use all");all.type="button";all.setAttribute("data-gx-tip","Use all of "+entry.by+"'s answers");
        all.addEventListener("click",function(){place.keep(function(){endPreview();folk.useAll(entry);},{anywhere:true,still:true});});
        outsideBanner.append(all);
      }
      if(!outsideBanner.isConnected){
        var firstQ=root.querySelector("gx-question");
        if(firstQ&&firstQ.parentNode)firstQ.parentNode.insertBefore(outsideBanner,firstQ);
        else root.insertBefore(outsideBanner,root.firstChild);
      }
      syncOptions();
      allPills();
      renderBar();
    }
    function exitPreview(){place.keep(endPreview,{anywhere:true,still:true});}
    function endPreview(){
      if(!previewState)return;
      var snap=previewState;
      previewState=null;
      if(one)one.preview(false);
      if(outsideBanner&&outsideBanner.isConnected)outsideBanner.remove();
      if(notesTitleEl)notesTitleEl.textContent=notesOrigTitle;
      if(notesCard)notesCard.classList.remove("gx-outside-preview");
      setPreviewHidden(bar,false);
      setPreviewHidden(document.getElementById("gx-answered"),false);
      if(snap.ownerAnswered){
        questions.forEach(function(q){q.unlock();});
        restore(snap.ownerAnswers||{});
        lock();showDelivery();
      }else{
        questions.forEach(function(q){q.unlock();});
        if(notes){notes.readOnly=false;if(notesCard)notesCard.hidden=false;}
        restore(snap.ownerAnswers||{});
        if(window.__gxReadOnly)reviewOnly();
        else{syncOptions();allPills();syncAnswerButton();}
      }
      if(ghostex.__setPreview)ghostex.__setPreview(false);
      if(one&&!button.disabled)one.start();
      renderBar();
    }
    renderBar();folk.load();
    document.body.insertBefore(outsideBar,document.body.firstChild);
    window.__ghostexPreviewOutside=function(name){
      if(!name){exitPreview();return;}
      var target=list.filter(function(x){return x.by.toLowerCase()===String(name).trim().toLowerCase();})[0]||list[0];
      if(target)enterPreview(target);
    };
  }
  if(!window.ghostex){button.disabled=true;askChanges.remove();writeNotes.remove();changeDrawer.remove();notesDrawer.remove();if(row)row.close();say("Can't send here",null,"This Ghostex can't send answers from a page; type them in the chat.");return;}
  document.addEventListener("gx-people",function(e){
    var since=e.detail&&e.detail.since||0;
    if(outsideBar){peopleCame(since);return;}
    var first=answerers().list;if(!first.length)return;
    place.keep(setupOutsideAnswers,{anywhere:true,still:true});
    /* The first ones to answer: all of them just came. */
    if(peopleCame)peopleCame(since||Math.min.apply(null,first.map(function(entry){return Date.parse(entry.answeredAt)||0;})));
  });
  one=sendOne(questions,{
    busy:function(){return pendingImages?"Wait for the image to finish saving.":"";},
    redraw:function(){syncOptions();allPills();syncAnswerButton();if(folk)folk.paint();if(typeof tallied==="function")tallied();},
    save:function(){ghostex.__saveDraft("kit",collect());},
    saved:function(){return ghostex.__saved();},
    send:pressSend,
    say:function(text){say("A card was not sent","Not sent",text,true);},
    place:place,
    done:function(answers){ghostex.__allSent(answers);lock();}
  });
  if(!one)questions.forEach(function(q){place.add({node:q.el,line:null,look:"open"});});
  if(ghostex.answered){restore(ghostex.answers||{});lock();showDelivery();setupOutsideAnswers();return;}
  if(ghostex.withdrawn){reviewOnly();say("You withdrew this page. No answer is needed.","Withdrawn");setupOutsideAnswers();return;}
  document.addEventListener("gx-answers-arrived",sayWhere);
  document.addEventListener("gx-answers-restored",function(){restore(ghostex.answers||{});lock();showDelivery();});
  /* An exported page has no Ghostex to send to: Send becomes Export answers, which shows the answers to copy or download, and the page stays open for more (exported.rs). */
  exported=!!ghostex.exported;
  if(exported){askChanges.remove();changeDrawer.remove();notesAttach.hidden=true;notesInput.placeholder=notesInput.placeholder.replace(", or paste images","");if(notes)notes.placeholder=notes.placeholder.replace(", or paste images","");barText(label,"Export answers","Export");button.setAttribute("data-gx-tip",sendTip("Export answers"));}
  prefill();questions.forEach(function(q){q.suggested=answerOf(q);});
  var saved=ghostex.__draft&&ghostex.__draft("kit");if(saved&&typeof saved==="object")restore(saved,true);pullNotesFromTarget();opened();syncOptions();
  syncAnswerButton();
  /* Pasted images: see the Clipboard DECISIONs on KIT_SCRIPT. */
  var pendingImages=0,kept={},keptSize=0,savedThumbs=ghostex.__draft&&ghostex.__draft("thumbs");
  function keepSmall(k,d){if(typeof d==="string"&&/^data:image\//.test(d)&&!kept[k]){small[k]=kept[k]=d;keptSize+=d.length;}}
  if(savedThumbs&&typeof savedThumbs==="object")Object.keys(savedThumbs).forEach(function(k){keepSmall(k,savedThumbs[k]);});
  if(window.__gxReadOnly){reviewOnly();setupOutsideAnswers();return;}
  if(one)one.start();
  /* A small JPEG of the pasted image for the draft, so a reopened page still shows its thumbnail. */
  function shrink(file){return new Promise(function(resolve){var url=URL.createObjectURL(file),img=new Image();
    img.onload=function(){var k=Math.min(1,112/Math.max(img.naturalWidth,img.naturalHeight,1)),c=document.createElement("canvas");c.width=Math.max(1,Math.round(img.naturalWidth*k));c.height=Math.max(1,Math.round(img.naturalHeight*k));var g=c.getContext("2d");g.fillStyle="rgb(128,128,128)";g.fillRect(0,0,c.width,c.height);g.drawImage(img,0,0,c.width,c.height);URL.revokeObjectURL(url);try{resolve(c.toDataURL("image/jpeg",0.7));}catch(x){resolve(null);}};
    img.onerror=function(){URL.revokeObjectURL(url);resolve(null);};img.src=url;});}
  function keepThumb(path,file){shrink(file).then(function(d){if(!d||keptSize+d.length>24000||button.disabled)return;kept[path]=small[path]=d;keptSize+=d.length;if(ghostex.__saveDraft)ghostex.__saveDraft("thumbs",kept);});}
  function nextImage(){var top=0;boxes().forEach(function(t){t.value.replace(/\[Image #(\d+)\]\(/g,function(_,n){top=Math.max(top,+n);});});return top+1;}
  function hint(area,text,error){if(area===notesInput){syncNotesHint(text||null,error);return;}var h=area.__gxHint;if(!h){h=el("div","gx-paste");(area.__gxPills||area.__gxBox||area).after(h);area.__gxHint=h;}h.textContent=text||"";h.classList.toggle("gx-error",!!error);h.hidden=!text;}
  /* Every picture is copied into the page at once: on Android its bytes stay in the other app or the photo picker, which may be gone or have changed them by the time an earlier picture is saved, and the web view refuses a changed file. */
  function hold(file){var held=new Response(file).arrayBuffer().then(function(bytes){return new Blob([bytes],{type:file.type});},function(){throw new Error("The image could not be read. Try adding it again.");});held.catch(function(){});return held;}
  /* A phone's link to the computer may still be coming back when the reader returns from its photo picker, or from the app the picture was copied in, so a request that never got through goes again for a while; an answer from the computer, refusal or not, is final. */
  function upload(file){
    if(exported)return Promise.reject(new Error("Pictures can't be added to an exported page. Describe them in words instead."));
    /* The phone tries its link again after about 15 seconds at worst. */
    var waits=[300,700,1500,2500,2500,2500,2500,2500,2500,2500,2500,2500];
    function post(){return fetch(base+"/image",{method:"POST",body:new Blob([file])}).catch(function(){
      if(!waits.length)throw new Error("The image was not added because your computer can't be reached. Try again.");
      return new Promise(function(go){setTimeout(go,waits.shift());}).then(post);});}
    return post().then(function(r){return r.json().catch(function(){return{};}).then(function(j){if(r.ok&&j.ok&&j.path)return j.path;throw new Error(j.error||"The image could not be saved.");});});
  }
  /* Writes a picture's reference into its box for each of `paths`: where the caret was when they were added (`batch.start` to `batch.end`), or at the end when the text changed since. Returns where the caret goes. */
  function placeImages(batch,paths){
    var area=batch.area,v=area.value,s=v===batch.original?batch.start:v.length,en=v===batch.original?batch.end:s;
    paths.forEach(function(p){var ref="[Image #"+nextImage()+"]("+p+")",lead=s>0&&!/\s/.test(v.charAt(s-1))?" ":"",ins=lead+ref+" ";v=v.slice(0,s)+ins+v.slice(en);s=en=s+ins.length;area.value=v;});
    return s;
  }
  /* The batches of pictures still being saved, each picture with its bytes as text. A change request sent meanwhile takes those along, since the page may be gone before they are saved: its boxes name each as `gx-image:<token>`, and gxserver saves it and writes its path there (change_pictures.rs). */
  var savingImages=[];
  syncUnsent();tellHost();
  function carried(held){
    var picture={token:"",data:"",path:""};
    try{picture.token=Array.prototype.map.call(crypto.getRandomValues(new Uint8Array(12)),function(n){return(n+256).toString(16).slice(1);}).join("");}catch(x){}
    picture.ready=held.then(function(blob){return new Promise(function(done){var r=new FileReader();r.onload=function(){var s=String(r.result||"");picture.data=s.slice(s.indexOf(",")+1);done();};r.onerror=function(){done();};r.readAsDataURL(blob);});},function(){}).then(function(){picture.read=true;});
    return picture;
  }
  /* Runs `use` with the pictures still being saved, while the boxes name them; at once unless one was added this very moment. */
  function withPictures(use){
    var reading=[];savingImages.forEach(function(b){b.pictures.forEach(function(p){if(!p.read&&!p.path)reading.push(p.ready);});});
    if(reading.length){Promise.all(reading).then(function(){withPictures(use);});return;}
    var areas=boxes(),was=areas.map(function(a){return a.value;}),pictures=[];
    try{
      savingImages.forEach(function(b){
        var target=b.area===notesInput&&notesTarget?{area:notesTarget,original:b.original,start:b.start,end:b.end}:b;
        placeImages(target,b.pictures.filter(function(p){return p.path||p.data;}).map(function(p){if(p.path)return p.path;pictures.push({token:p.token,data:p.data});return"gx-image:"+p.token;}));
      });
      use(pictures);
    }finally{areas.forEach(function(a,i){a.value=was[i];});}
  }
  /* Saves `files` one after another and writes each into the box as `[Image #N](path)`: over `at` (`{start,end}`, where the caret was when they were pasted or picked), at its end without one. */
  function addImages(area,files,at){
    var original=area.value,ed=area.__gxBox,start=at?at.start:original.length,paths=[],holds=files.map(hold);
    var batch={area:area,original:original,start:start,end:at?at.end:start,pictures:exported?[]:holds.map(carried)};
    savingImages.push(batch);pendingImages++;tellHost();hint(area,files.length>1?"Saving the images…":"Saving the image…");
    return holds.reduce(function(chain,held,i){return chain.then(function(){return held;}).then(function(f){return upload(f).then(function(p){paths.push(p);if(batch.pictures[i])batch.pictures[i].path=p;knownImage(p,f);if(area.__gxThumbs||(area===notesInput&&notesTarget&&notesTarget.__gxThumbs))keepThumb(p,f);});});},Promise.resolve()).then(function(){hint(area,"");},function(error){hint(area,error&&error.message||"The image could not be saved.",true);}).then(function(){return new Promise(function(go){whenWritten(area,go);});}).then(function(){
      pendingImages--;savingImages.splice(savingImages.indexOf(batch),1);if(!paths.length)return;
      var caret=ed&&document.activeElement===ed?caretIn(ed):null,fresh=area.value===original,s=placeImages(batch,paths);
      edited(area);
      /* The caret goes on behind the picture, unless the reader has moved it or typed on meanwhile. */
      if(caret&&fresh)setCaret(ed,caret.start===batch.start?s:caret.start>batch.start?caret.start+area.value.length-original.length:caret.start);
    });
  }
  root.addEventListener("input",function(e){if(e.target&&e.target.matches&&e.target.matches("textarea.gx-note,textarea.gx-text"))pills(e.target);},true);
  function handlePasteImages(e){
    var t=e.target,ed=t&&t.closest&&t.closest(".gx-box"),area=ed?ed.__gxArea:t&&t.matches&&t.matches("textarea.gx-note,textarea.gx-text")?t:null;
    if(!area||area.readOnly||button.disabled)return;
    var files=[];Array.prototype.forEach.call(e.clipboardData&&e.clipboardData.items||[],function(i){if(i.kind==="file"&&/^image\//.test(i.type)){var f=i.getAsFile();if(f)files.push(f);}});
    if(!files.length)return;
    e.preventDefault();
    addImages(area,files,ed&&caretIn(ed));
  }
  root.addEventListener("paste",handlePasteImages,true);
  notesDrawer.addEventListener("paste",handlePasteImages,true);
  if(!exported&&notesTarget){
    notesAttach.addEventListener("mousedown",function(e){e.preventDefault();});
    notesAttach.addEventListener("click",function(){
      if(notesTarget.readOnly||button.disabled)return;
      var ed=notesInput.__gxBox,before=notesInput.value,at=ed&&caretIn(ed),pick=el("input");pick.type="file";pick.accept="image/png,image/jpeg,image/gif,image/webp,image/bmp";pick.multiple=true;pick.hidden=true;
      document.body.append(pick);
      function finish(){pick.remove();if(!notesTarget.readOnly&&!button.disabled&&ed&&document.activeElement!==ed){ed.focus();setCaret(ed,at&&notesInput.value===before?at.end:notesInput.value.length);}}
      pick.addEventListener("cancel",finish);
      pick.addEventListener("change",function(e){e.stopPropagation();var files=Array.prototype.slice.call(pick.files||[]);finish();if(files.length&&!notesTarget.readOnly&&!button.disabled)addImages(notesInput,files,notesInput.value===before?at:null);});
      pick.click();
    });
  }
  /* The box and its buttons (Attach, the microphone), which sit over its top right corner. */
  function fieldOf(area){var field=area.parentNode;if(!field.classList.contains("gx-field")){field=el("div","gx-field");area.before(field);field.append(area,area.__gxBox);}return field;}
  /* Attach: see the Clipboard 2026-12-24 DECISION on KIT_SCRIPT. An exported page has nowhere to save a picture. */
  if(!exported)boxes().forEach(function(area){
    var ed=area.__gxBox;if(!ed||area.__gxAttach)return;
    var field=fieldOf(area),clip=el("button","gx-attach");clip.type="button";clip.innerHTML=CLIP_ICON;clip.setAttribute("aria-label","Attach images");clip.setAttribute("data-gx-tip","Attach images");area.__gxAttach=clip;field.append(clip);
    /* The press leaves the keyboard and the caret in the box, which shows where the picture will land. */
    clip.addEventListener("mousedown",function(e){e.preventDefault();});
    clip.addEventListener("click",function(){
      if(area.readOnly||button.disabled)return;
      var before=area.value,at=caretIn(ed),pick=el("input");pick.type="file";pick.accept="image/png,image/jpeg,image/gif,image/webp,image/bmp";pick.multiple=true;pick.hidden=true;
      /* The picker takes the focus on a phone, so the box keeps its button and gets the caret back. In the document, or Safari may drop the picker's answer. */
      field.classList.add("gx-attaching");document.body.append(pick);
      function finish(){pick.remove();field.classList.remove("gx-attaching");if(!area.readOnly&&!button.disabled&&document.activeElement!==ed){ed.focus();setCaret(ed,at&&area.value===before?at.end:area.value.length);}}
      pick.addEventListener("cancel",finish);
      pick.addEventListener("change",function(e){e.stopPropagation();var files=Array.prototype.slice.call(pick.files||[]);finish();if(files.length&&!area.readOnly&&!button.disabled)addImages(area,files,area.value===before?at:null);});
      pick.click();
    });
    boxState(area);
  });
  /* Dictate: see the CDXC:Dictate 2026-11-16 DECISION in apps/desktop/src/app/window/visual_page_modal/page_dictation.rs. Where the page's host can dictate (`__ghostexHostDictate`: the floating page window) each box gets a microphone; the host records and transcribes, and the words go in at the caret (or over the selection) the box had when the recording started while its text is unchanged, at its end otherwise. */
  var dictateHost=typeof window.__ghostexHostDictate==="function"?window.__ghostexHostDictate:null;
  if(dictateHost){
    var MIC_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 5a3 3 0 0 1 6 0v5a3 3 0 0 1-6 0z"/><path d="M5 10a7 7 0 0 0 14 0"/><path d="M8 21h8"/><path d="M12 17v4"/></svg>',
      STOP_ICON='<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="6.5" y="6.5" width="11" height="11" rx="2" fill="currentColor"/></svg>',
      SPIN_ICON='<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 3a9 9 0 1 0 9 9"/></svg>';
    var dictPhase="idle",dictTarget=null,keyboard=!window.matchMedia||matchMedia("(pointer:fine)").matches;
    dictStop=function(){if(dictPhase!=="idle")dictateHost("cancel");};
    dictStopFor=function(a){if(dictPhase!=="idle"&&dictTarget&&dictTarget.area===a)dictateHost("cancel");};
    /* Only a changed icon is redrawn, and the icon takes no pointer: a new icon under a press loses its click (CDXC:Dictate 2026-11-21 WHY in apps/desktop/src/app/page_dictation.rs). */
    var micLook=function(){boxes().concat(notesTarget?[notesInput]:[]).forEach(function(a){var m=a.__gxMic;if(!m)return;
      var mine=!!dictTarget&&dictTarget.area===a,rec=mine&&(dictPhase==="recording"||dictPhase==="starting"),busy=mine&&dictPhase==="transcribing",tip=rec?"Stop and transcribe":busy?"Transcribing…":"Dictate";
      m.classList.toggle("gx-mic-on",rec);m.classList.toggle("gx-mic-busy",busy);var icon=rec?STOP_ICON:busy?SPIN_ICON:MIC_ICON;if(m.__gxIcon!==icon){m.innerHTML=icon;m.__gxIcon=icon;}
      m.setAttribute("aria-label",tip);m.setAttribute("data-gx-tip",tip);m.setAttribute("aria-pressed",rec?"true":"false");m.disabled=button.disabled||(dictPhase!=="idle"&&!mine);});};
    var dictHint=function(a,text,error){hint(a,text,error);a.__gxDictHint=!!text&&!error;};
    function wireMic(area,m){
      var ed=area.__gxBox;if(!ed)return;
      area.__gxMic=m;
      m.addEventListener("mousedown",function(e){e.preventDefault();});
      m.addEventListener("click",function(){
        if(area.readOnly||button.disabled)return;
        if(dictPhase==="idle"){if(document.activeElement!==ed)area.focus();var c=caretIn(ed),v=area.value;dictTarget={area:area,value:v,start:c?c.start:v.length,end:c?c.end:v.length};boxes().concat(notesTarget?[notesInput]:[]).forEach(function(b){if(b.__gxDictHint)dictHint(b,"");});}
        else if(!dictTarget||dictTarget.area!==area||dictPhase==="transcribing")return;
        dictateHost("toggle");
      });
    }
    boxes().forEach(function(area){
      var ed=area.__gxBox;if(!ed||area.__gxMic)return;
      var field=fieldOf(area),m=el("button","gx-mic");field.classList.add("gx-dictates");field.append(m);m.type="button";
      wireMic(area,m);
      boxState(area);
    });
    if(notesTarget){notesMic.hidden=false;wireMic(notesInput,notesMic);}
    micLook();
    /* Escape cancels a recording or a transcription (the recording is kept on the computer). */
    function cancelDictOnEsc(e){if(e.key==="Escape"&&dictPhase!=="idle"){e.preventDefault();e.stopPropagation();dictateHost("cancel");}}
    document.addEventListener("keydown",cancelDictOnEsc,true);
    window.addEventListener("gx-dictation",function(e){
      var d=e.detail||{},t=dictTarget,a=t&&t.area;
      if(typeof d.phase==="string"){dictPhase=d.phase;
        if(a){if(d.phase==="starting")dictHint(a,"Starting the microphone…");else if(d.phase==="recording")dictHint(a,keyboard?"Listening… press the microphone again to transcribe, or Escape to cancel.":"Listening… tap the microphone again to transcribe.");else if(d.phase==="transcribing")dictHint(a,"Transcribing…");
          /* A cancel kept the recording (`restorable`, CDXC:Dictate 2026-11-21 in apps/desktop/src/app/voice_agent/dictation.rs): say so, with Restore, which types it into this box. */
          else if(d.restorable&&!a.readOnly&&!button.disabled){dictHint(a,"Dictation cancelled. Your recording is kept.");var r=el("button","gx-dict-restore","Restore");r.type="button";r.setAttribute("data-gx-tip","Transcribe the cancelled recording into this box");r.addEventListener("mousedown",function(e){e.preventDefault();});r.addEventListener("click",function(){dictateHost("restore");});(a===notesInput?notesHint:a.__gxHint).append(r);}
          else if(a.__gxDictHint)dictHint(a,"");}}
      if(typeof d.text==="string"&&d.text.trim()&&a)whenWritten(a,function(){
        if(a.readOnly||button.disabled)dictHint(a,"Your answers were already sent, so the dictated words were not added.",true);
        else{var v=a.value,s,en;if(v===t.value){s=t.start;en=t.end;}else{var c=a.__gxBox&&document.activeElement===a.__gxBox?caretIn(a.__gxBox):null;s=c?c.start:v.length;en=c?c.end:v.length;}
          var lead=s>0&&!/\s/.test(v.charAt(s-1))?" ":"",tail=en<v.length&&!/\s/.test(v.charAt(en))?" ":"",ins=lead+d.text.trim()+tail;
          a.value=v.slice(0,s)+ins+v.slice(en);edited(a);s+=ins.length;if(a.__gxBox&&document.activeElement===a.__gxBox)setCaret(a.__gxBox,s);t.value=a.value;t.start=t.end=s;}});
      if(d.error&&a)dictHint(a,d.message||d.error,true);
      micLook();
    });
  }
  allPills();
  setupOutsideAnswers();
  /* A newer draft than the one the page was served came after it loaded (PAGE_API's "gx-draft", sent only before the reader changed anything): show it. */
  document.addEventListener("gx-draft",function(){if(button.disabled||previewState)return;var s=ghostex.__draft("kit"),t=ghostex.__draft("thumbs");boxes().forEach(function(b){b.value="";});if(s&&typeof s==="object")restore(s,true);else{restore({});prefill();}pullNotesFromTarget();opened();if(folk)folk.load();if(t&&typeof t==="object")Object.keys(t).forEach(function(k){keepSmall(k,t[k]);});syncOptions();allPills();syncAnswerButton();if(one)one.start();});
  function send(out,sent){
    if(ghostex.answered||button.disabled)return;
    if(pendingImages){say("Saving image",null,"Wait for the image to finish saving.",true);return;}
    if(exported){say("");ghostex.submit(out).then(function(){say("Answers exported","Exported","Answers exported. Send them back to whoever shared this page.");});return;}
    var sendingReply=hasReply();
    button.disabled=true;say(seen&&!sendingReply?"Marking as seen\u2026":"Sending\u2026");
    /* A send that can't reach Ghostex keeps trying with everything left as typed, and says so (PAGE_API's submit). */
    /* A card that waits for its Live page stays open (kit/send_one.js). */
    ghostex.__leaveOpen(one?one.waiting():[]);
    ghostex.submit(out,function(message){say("Not sent yet",null,message,true);}).then(function(j){if(sent)sent();lock();showDelivery();if(j&&j.unchanged)say("Nothing changed",null,"Nothing changed, so nothing was sent.");},function(error){button.disabled=false;syncAnswerButton();say("Not sent yet",null,error&&error.message||"Your answers were not sent.",true);});
  }
  /* CDXC:SessionChat 2026-12-13 DECISION: "i dont like needing to hit send twice when i keep the default answers selected ... I wanna hit the send just once pls." One press of Send (or Cmd/Ctrl+Enter) sends, Recommended picks included: the press is the user's own action. Supersedes the 2026-12-12 confirmation tooltip that asked for a second press. Untouched picks still never send on their own (retire.rs, draft_carry.rs). */
  /* A declaration, not a function expression: the pick-rows bar above wires it before this line runs, and a handler name it can't find throws and stops setup with Send left unwired. */
  function pressSend(){
    if(button.disabled||button.hidden||!pressed())return;
    /* Someone else's answers on show are never the reader's change; `submit` says why nothing goes. */
    var first=one&&!pendingImages&&!previewState&&one.changes();if(!first){send(collect());return;}
    button.disabled=true;say("Sending\u2026");
    first().then(function(){button.disabled=false;stillPressed();send(collect());},function(error){button.disabled=false;say("Not sent yet",null,error.message,true);});
  }
  button.addEventListener("click",pressSend);
  document.addEventListener("keydown",function(e){
    if(e.key!=="Enter"||e.isComposing||button.disabled)return;
    if((e.ctrlKey||e.metaKey)&&!e.shiftKey&&!e.altKey){if(bare&&changeDrawer.hidden&&!hostOpen)return;e.preventDefault();if(e.repeat)return;if(changeDrawer&&!changeDrawer.hidden)submitChangeRequest();else if(hostOpen)openChangeBox(false);else pressSend();}
  });
  /* The app's question keys (issue #1069, CDXC:Hotkeys 2026-12-03 DECISION in packages/settings-catalog/src/hotkey_definitions.rs): the page's window catches them before the page and calls `step` with next, back, up, down, pick or note. Next walks the questions, then "Anything else?", then Send; Back walks back; Up and Down move between the focused question's answers; Pick picks (or ticks, on a pick-any question) the answer in focus, types in a text question, and on Send sends; Note puts the keyboard in the focused question's note box (or "Anything else?"). The focused question and answer wear an outline that moves, never a fill. `stepKeys` gets the keys' labels for the Send button's tooltip. */
  var stepAt=-1,stepAnswer=-1,stepOn=null;
  function stepName(slot){return slot.q||(slot.notes?"notes":"send");}
  function stepSlots(){var s=questions.filter(function(q){return !q.el.hidden&&!(one&&one.isShut(q));}).map(function(q){return{q:q,el:q.el};});if(notesCard&&notes&&!notes.hidden)s.push({notes:true,el:notesCard});s.push({send:true,el:row?row.main():button});return s;}
  function stepPaint(scroll){
    Array.prototype.forEach.call(document.querySelectorAll(".gx-step-on,.gx-step-answer"),function(n){n.classList.remove("gx-step-on","gx-step-answer");});
    var slot=stepSlots()[stepAt];if(!slot)return;stepOn=stepName(slot);slot.el.classList.add("gx-step-on");if(allAsked&&slot.q)allAsked.at(slot.q);
    var c=slot.q&&slot.q.choices[stepAnswer];if(c)c.button.classList.add("gx-step-answer");
    if(scroll)(c&&c.button.offsetParent?c.button:slot.el).scrollIntoView({block:"nearest",behavior:"smooth"});
  }
  function stepEnter(){var slot=stepSlots()[stepAt],cs=slot&&slot.q?slot.q.choices:[];stepAnswer=-1;for(var i=0;i<cs.length;i++)if(cs[i].on()){stepAnswer=i;break;}if(stepAnswer<0&&cs.length)stepAnswer=0;}
  /* The question keys go on from the question the list or its arrows went to. */
  function stepTo(q){var slots=stepSlots();for(var i=0;i<slots.length;i++)if(slots[i].q===q){stepAt=i;stepOn=stepName(slots[i]);stepEnter();if(document.querySelector(".gx-step-on"))stepPaint(false);return;}}
  function stepBox(slot){var area=slot.q?slot.q.el.querySelector("textarea.gx-note,textarea.gx-text"):notes;if(!area||area.readOnly||area.hidden)return false;(area.__gxBox||area).focus();return true;}
  window.__ghostexKit.step=function(kind){
    if(button.disabled||bare||previewState)return false;
    var slots=stepSlots(),a=document.activeElement;
    /* A card sent since the last key (here or on another device) left the walk: stay on the question that wears the outline, or go to the one after it when that was the one sent. */
    if(stepOn&&stepAt>=0&&(!slots[stepAt]||stepName(slots[stepAt])!==stepOn)){
      var still=slots.map(stepName).indexOf(stepOn);
      if(still>=0)stepAt=still;else{stepAt=Math.min(stepAt,slots.length-1);stepEnter();stepPaint(true);return true;}
    }
    if(stepAt<0||stepAt>=slots.length){stepAt=0;stepEnter();if(kind==="next"||kind==="back"){stepPaint(true);return true;}}
    var slot=slots[stepAt],cs=slot.q?slot.q.choices:[];
    if(kind==="next"||kind==="back"){var to=Math.max(0,Math.min(slots.length-1,stepAt+(kind==="next"?1:-1)));if(to!==stepAt){stepAt=to;stepEnter();}if(a&&a!==document.body&&a.blur)a.blur();}
    else if(kind==="up"||kind==="down"){if(cs.length)stepAnswer=Math.max(0,Math.min(cs.length-1,stepAnswer+(kind==="down"?1:-1)));}
    else if(kind==="pick"){
      if(slot.send){stillPressed();button.click();return true;}
      var c=cs[stepAnswer];
      if(c){if(!c.button.disabled&&(slot.q.multiple||!c.on()))c.button.click();}else stepBox(slot);
    }
    else if(kind==="note")stepBox(slot.send&&notes?{notes:true}:slot);
    stepPaint(true);return true;
  };
  /* CDXC:LivePages 2026-12-18 DECISION: User (Q1885), of the Send button's tooltip that also listed "Pick [Ctrl][Alt][Shift][Enter]": "remove it from there, the hotkeys shown there should be for the one related to sending to agent (that's the button there)". So the Pick key the window hands over is shown nowhere; it keeps working. The keys of Next and Back are the tooltips of the arrows at the right edge (kit/question_list.js). */
  window.__ghostexKit.stepKeys=function(keys){if(allAsked&&keys)allAsked.keys(keys.back,keys.next);};
}
