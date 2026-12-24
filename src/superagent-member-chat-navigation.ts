interface MemberChatDependencies {
  loadThreads(botId:string):Promise<readonly { channelId:string; sessionId:string }[]>;
  reloadSessions():Promise<void>;
  sessionExists(sessionId:string):boolean;
  closeWorkspace():void;
  selectSession(sessionId:string):Promise<void>;
}

/** Never open a stale selection after a native read, nor fall back to another chat. */
export async function navigateMemberChat(botId:string, sessionId:string, isCurrent:()=>boolean,
  deps:MemberChatDependencies):Promise<void> {
  if (!isCurrent()) return;
  const threads=await deps.loadThreads(botId);
  if (!isCurrent()) return;
  if (!threads.some(thread=>thread.channelId==='superagent' && thread.sessionId===sessionId))
    throw new Error('The native bot conversation is no longer available.');
  await deps.reloadSessions();
  if (!isCurrent()) return;
  if (!deps.sessionExists(sessionId)) throw new Error('The native bot conversation is no longer available.');
  deps.closeWorkspace();
  await deps.selectSession(sessionId);
}
