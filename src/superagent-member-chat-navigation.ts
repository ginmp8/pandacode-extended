interface MemberChatDependencies {
  loadThreads(botId:string):Promise<readonly { channelId:string; sessionId:string }[]>;
  reloadSessions():Promise<void>;
  sessionExists(sessionId:string):boolean;
  closeWorkspace():void;
  selectSession(sessionId:string):Promise<void>;
}

/** A context that leaves and later returns is not the original navigation request. */
export function createMemberChatEpoch() {
  let epoch=0;
  let context:string|undefined;
  const observe=(key:string):void=>{
    if (key!==context) { context=key; epoch++; }
  };
  return {
    observe,
    begin(key:string):number { observe(key); return ++epoch; },
    isCurrent(token:number,key:string):boolean { observe(key); return token===epoch; },
  };
}

/** Never open a stale selection after a native read, nor fall back to another chat. */
export async function navigateMemberChat(botId:string, sessionId:string, isCurrent:()=>boolean,
  deps:MemberChatDependencies):Promise<void> {
  if (!isCurrent()) return;
  let threads:Awaited<ReturnType<MemberChatDependencies['loadThreads']>>;
  try {
    threads=await deps.loadThreads(botId);
  } catch (cause) {
    if (!isCurrent()) return;
    throw cause;
  }
  if (!isCurrent()) return;
  if (!threads.some(thread=>thread.channelId==='superagent' && thread.sessionId===sessionId))
    throw new Error('The native bot conversation is no longer available.');
  try {
    await deps.reloadSessions();
  } catch (cause) {
    if (!isCurrent()) return;
    throw cause;
  }
  if (!isCurrent()) return;
  if (!deps.sessionExists(sessionId)) throw new Error('The native bot conversation is no longer available.');
  deps.closeWorkspace();
  await deps.selectSession(sessionId);
}
