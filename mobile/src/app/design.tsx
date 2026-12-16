// One artboard (?device=&project= or &session=, &name=): the computer's rendered preview, which
// pinches to zoom on iOS (Android has a 1×/2×/3× zoom button and scrolls inside the preview), with the comments pinned on it; a tap drops a new pin and opens a field
// for the comment (design.comment). Below, the artboard's comments, open first, each with Resolve
// or Reopen (design.resolve). The desktop's Design canvas and the agent see the same comments.
import { Image } from 'expo-image';
import { Stack, useLocalSearchParams } from 'expo-router';
import { useCallback, useEffect, useRef, useState, type ComponentRef } from 'react';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { SafeAreaView } from 'react-native-safe-area-context';
import type { KeyboardAwareScrollViewRef } from 'react-native-keyboard-controller';
import { hasGlass } from '../ui/Glass.tsx';
import { AccessibilityInfo, Alert, Modal, Platform, type NativeScrollEvent, type NativeSyntheticEvent, Pressable, RefreshControl, ScrollView, StyleSheet, Text, TextInput, useWindowDimensions, View } from 'react-native';
import { useHostAllows, useHostSupports } from '../connect/api/capabilities.ts';
import { AccessNote } from '../ui/AccessNote.tsx';
import { addComment, commentLimit, listComments, MAX_COMMENT_BYTES, previewArtboard, setCommentStatus, type DesignComment } from '../connect/api/design.ts';
import { outdated } from '../connect/rpc.ts';
import { Banner, Button, Card, EmptyState, geometry, haptic, InnerCard, Row, Toggle, type } from '../ui/ds/index.ts';
import { androidPreviewHeight, artboardTitle, commentLabel, groupPins, pinGroupLabel, pinScrollOffset, nextZoom, OUTSIDE_PREVIEW, pinPoint, pinnedComments, previewAspect, rememberAspect, rememberedAspect, resolvedHidden, setResolvedHidden, tapToArtboard, threadOrder, whereLabel, type Point, type PreviewSize } from '../ui/design/geometry.ts';
import { pinLook, type PinKind } from '../ui/design/pins.ts';
import { CommentRow } from '../ui/design/CommentRow.tsx';
import { CardTitled, Failed, glyph, Loading, styles as hub, useComputerName, useLoad } from '../ui/hub/common.tsx';
import { HeaderActions } from '../ui/HeaderActions.tsx';
import { PUSHED_HEADER, PushedScroll, usePushedScroll } from '../ui/PushedScroll.tsx';
import { useColors } from '../ui/theme.ts';
import { DISCARD_TITLE, useDiscardGuard } from '../ui/useDiscardGuard.ts';

const DESIGN_ICON = glyph({ ios: 'paintbrush.pointed', android: 'brush' });
const PIN_SIZE = 22;
const PIN_TARGET = 44;
const SELECTED_PIN_SIZE = 32;
const SELECTED_PIN_BORDER = 3;
const MAX_ZOOM = 4;
const PINCH_ZOOM = Platform.OS === 'ios';
const MAX_COMMENT = MAX_COMMENT_BYTES;

const pinSize = (selected?: boolean) => (selected ? SELECTED_PIN_SIZE : PIN_SIZE);

/** A numbered disc on the preview. With `onPress` it is a button (its hit area grown to PIN_TARGET); without, taps pass through. */
function Pin({ at, number, kind, zoom, selected, label, grouped, onPress }: { at: Point; number: number | string; kind: PinKind; zoom: number; selected?: boolean;  label?: string; grouped?: boolean; onPress?: () => void }) {
  const colors = useColors();
  const size = pinSize(selected);
  const tone = pinLook(colors, kind, selected);
  const frame = { left: at.x - size / 2, top: at.y - size / 2, width: size, height: size, borderRadius: size / 2 };
  const layer = kind === 'draft' ? 4 : (kind === 'open' ? 2 : 0) + Number(!!selected);
  // Native pinch scales the whole preview. Counter-scale the disc and its hit area together.
  const look = [styles.pin, frame, grouped && styles.clusterPin, selected && styles.selectedPin,
    { transform: [{ scale: 1 / zoom }], zIndex: layer, elevation: selected && kind !== 'resolved' ? 4 : 0, backgroundColor: tone.fill, borderColor: tone.ring, shadowColor: colors.tint }];
  const digits = <Text numberOfLines={1} adjustsFontSizeToFit style={[type.caption, styles.pinText, { color: tone.text }]}>{grouped ? `${number}+` : number}</Text>;
  if (!onPress) return <View pointerEvents="none" style={look}>{digits}</View>;
  return (
    <Pressable onPress={onPress} hitSlop={Math.max(0, (PIN_TARGET - size) / 2)} style={look}
      accessibilityRole="button" accessibilityLabel={label} accessibilityState={{ selected: !!selected }} accessibilityHint={grouped ? 'Opens a list of comments at this spot' : 'Shows this comment in the list'}>
      {digits}
    </Pressable>
  );
}

export default function DesignScreen() {
  const params = useLocalSearchParams<{ device: string; project?: string; session?: string; name: string; boardError?: string }>();
  const device = params.device ?? '';
  const name = params.name ?? '';
  const boardError = params.boardError?.trim();
  const t = { projectId: params.project || undefined, sessionId: params.session || undefined };
  const scroll = usePushedScroll();
  const headerHeight = useHeaderHeight();
  // Stay still until the OS answers, and follow changes while the screen remains open.
  const [reduceMotion, setReduceMotion] = useState(true);
  useEffect(() => {
    let active = true;
    let changed = false;
    const subscription = AccessibilityInfo.addEventListener('reduceMotionChanged', value => {
      changed = true;
      setReduceMotion(value);
    });
    void AccessibilityInfo.isReduceMotionEnabled().then(value => {
      if (active && !changed) setReduceMotion(value);
    }).catch(() => {});
    return () => { active = false; subscription.remove(); };
  }, []);
  const colors = useColors();
  const { width, height: windowHeight } = useWindowDimensions();
  // The preview's shown width: measured, with the screen's margins as the first guess.
  const [measured, setMeasured] = useState(0);
  const shownWidth = measured || width - geometry.screenMargin * 4;
  const computer = useComputerName(device);
  const supported = useHostSupports(device, 'design.comments');
  const canComment = useHostAllows(device, 'design.comment');
  const canResolve = useHostAllows(device, 'design.resolve');
  const key = `${device}/${t.projectId}/${t.sessionId}/${name}`;
  const aspectScope = { device, ...t };
  const aspectBoard = name;
  const resolvedKey = JSON.stringify([device, t.projectId ?? '', t.sessionId ?? '', name]);

  const loadPreview = useCallback(() => previewArtboard(device, t, name), [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const loadComments = useCallback(() => listComments(device, t, name), [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const preview = useLoad(supported ? loadPreview : null, key);
  const comments = useLoad(supported ? loadComments : null, key);
  const [pixels, setPixels] = useState<{ uri: string; width: number; height: number } | null>(null);
  const [draft, setDraft] = useState<{ at: Point } | null>(null);
  const [text, setText] = useState('');
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState('');
  const [selected, setSelected] = useState<string | null>(null);
  const [resolvedChoice, setResolvedChoice] = useState<{ key: string; hide: boolean } | null>(null);
  const hideResolved = resolvedChoice?.key === resolvedKey ? resolvedChoice.hide : resolvedHidden(resolvedKey);
  const [refreshing, setRefreshing] = useState(false);
  const [stepZoom, setStepZoom] = useState(1);
  const [pinPicker, setPinPicker] = useState<{ key: string; id: string } | null>(null);
  const pageScroll = useRef<KeyboardAwareScrollViewRef>(null);
  const previewScroll = useRef<ComponentRef<typeof ScrollView>>(null);
  const horizontalPreviewScroll = useRef<ComponentRef<typeof ScrollView>>(null);
  const listTop = useRef(0);
  const listRef = useRef<ComponentRef<typeof View>>(null);
  const rowRefs = useRef(new Map<string, ComponentRef<typeof View>>());
  const previewTop = useRef(0);
  const [pinch, setPinch] = useState({ view: key, scale: 1 });
  const pinchZoom = PINCH_ZOOM && pinch.view === key ? pinch.scale : 1;
  const trackPinch = PINCH_ZOOM ? (e: NativeSyntheticEvent<NativeScrollEvent>) => {
    const reported = e.nativeEvent.zoomScale;
    const scale = typeof reported === 'number' && Number.isFinite(reported) && reported > 0 ? reported : 1;
    setPinch(previous => previous.view === key && previous.scale === scale ? previous : { view: key, scale });
  } : undefined;
  const release = useDiscardGuard(!!draft && !!text.trim(), { message: 'Your comment isn’t posted.' });

  const activePreview = preview.value;
  const loadedPixels = activePreview && pixels?.uri === activePreview.uri ? pixels : null;
  const size: PreviewSize | null = activePreview && loadedPixels
    ? { width: loadedPixels.width, height: loadedPixels.height, scale: activePreview.scale }
    : null;
  // Reserve the final shape before the image loads: the host's reported size, else the last shape drawn for this board.
  const shownHeight = previewAspect(loadedPixels, activePreview, rememberedAspect(aspectScope, aspectBoard)) * shownWidth;
  // The drawn size: the shown one, times Android's zoom step.
  const zoom = PINCH_ZOOM ? 1 : stepZoom;
  const drawnWidth = shownWidth * zoom;
  const drawnHeight = shownHeight * zoom;
  const viewportHeight = PINCH_ZOOM ? shownHeight : androidPreviewHeight(shownHeight, windowHeight);
  const draftPin = draft && size ? pinPoint({ ...draft.at, width: 0, height: 0 }, size, drawnWidth, SELECTED_PIN_SIZE / 2 / pinchZoom) : null;
  const pinAt = (c: DesignComment) => size ? pinPoint(c.bbox, size, drawnWidth, PIN_TARGET / 2 / pinchZoom) : null;
  const allThread = threadOrder(comments.value?.comments ?? [], name);
  const resolvedCount = allThread.filter(c => c.status === 'resolved').length;
  const thread = hideResolved ? allThread.filter(c => c.status === 'open') : allThread;
  const pinOrder = groupPins(pinnedComments(thread), pinAt, selected, PIN_TARGET, pinchZoom);
  const pickedGroup = pinPicker?.key === key ? pinOrder.find(group => group.comments[0].id === pinPicker.id && group.comments.length > 1) : undefined;
  const closePinPicker = () => setPinPicker(null);
  // Forget an invalidated group before committing the render, so it cannot reopen later.
  if (pinPicker && !pickedGroup) setPinPicker(null);

  /** Selects a comment from the list and brings its pin into view: the preview scrolls to it, then the page. */
  const select = (comment: DesignComment) => {
    const next = comment.id === selected ? null : comment.id;
    setSelected(next);
    const group = next ? pinOrder.find(group => group.comments.some(c => c.id === next)) : undefined;
    const at = group?.at;
    if (!at) return;
    const inner = pinScrollOffset(at, pinchZoom, { width: shownWidth, height: viewportHeight }, { width: drawnWidth, height: drawnHeight });
    if (!PINCH_ZOOM) {
      previewScroll.current?.scrollTo({ y: inner.y, animated: !reduceMotion });
      horizontalPreviewScroll.current?.scrollTo({ x: inner.x, animated: !reduceMotion });
    } else if (pinchZoom > 1) previewScroll.current?.scrollTo({ ...inner, animated: !reduceMotion });
    const pinOnPage = previewTop.current + at.y * pinchZoom - inner.y;
    pageScroll.current?.scrollTo({ y: Math.max(0, Math.round(pinOnPage - windowHeight / 2)), animated: !reduceMotion });
  };

  /** A tapped pin selects its comment and scrolls the page to its row. */
  const selectFromPin = (comment: DesignComment) => {
    haptic('selection');
    setSelected(comment.id);
    const row = rowRefs.current.get(comment.id);
    if (!row || !listRef.current) return;
    row.measureLayout(listRef.current, (_x, y) => {
      pageScroll.current?.scrollTo({ y: Math.max(0, Math.round(listTop.current + y - (hasGlass ? headerHeight : 0) - geometry.sectionGap)), animated: !reduceMotion });
    });
  };

  const toggleResolved = (hide: boolean) => {
    setResolvedHidden(resolvedKey, hide);
    setResolvedChoice({ key: resolvedKey, hide });
    if (hide) setSelected(current => allThread.some(c => c.id === current && c.status === 'resolved') ? null : current);
  };

  const refresh = async () => {
    setRefreshing(true);
    await Promise.all([preview.reload(), comments.reload()]);
    setRefreshing(false);
  };
  const tap = (shown: Point) => {
    if (!size || !canComment) return;
    haptic('light');
    setSelected(null);
    setDraft({ at: tapToArtboard(shown, size, drawnWidth) });
  };
  const saving = busy === 'new';
  const cancel = () => {
    if (saving) return;
    const discard = () => {
      setDraft(null);
      setText('');
      setError('');
    };
    if (!text.trim()) return discard();
    Alert.alert(DISCARD_TITLE, 'Your comment isn’t posted.', [
      { text: 'Keep Editing', style: 'cancel' },
      { text: 'Discard', style: 'destructive', onPress: discard },
    ]);
  };
  const submit = async () => {
    const body = text.trim();
    if (!draft || !body || busy || commentLimit(body).over) return;
    setBusy('new');
    setError('');
    try {
      await addComment(device, t, name, draft.at.x, draft.at.y, body);
      haptic('success');
      release();
      setDraft(null);
      setText('');
      await comments.reload();
    } catch (e) {
      haptic('error');
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };
  const toggle = async (comment: DesignComment) => {
    if (busy) return;
    setBusy(comment.id);
    setError('');
    try {
      await setCommentStatus(device, t, comment.id, comment.status === 'open' ? 'resolved' : 'open');
      haptic('success');
      await comments.reload();
    } catch (e) {
      haptic('error');
      setError((e as Error).message);
    } finally {
      setBusy(null);
    }
  };

  const header = <><Stack.Screen options={{ ...PUSHED_HEADER, title: artboardTitle(name) }} /><HeaderActions /></>;
  const page = (children: React.ReactNode) => (
    <PushedScroll scroll={scroll} scrollRef={pageScroll} refreshControl={<RefreshControl refreshing={refreshing} onRefresh={refresh} />}>{header}{children}</PushedScroll>
  );
  if (!supported) return page(<EmptyState icon={DESIGN_ICON} title={outdated(computer)} style={hub.empty} />);

  const previewContent = activePreview && (
    <View>
    <Pressable onPress={e => tap({ x: e.nativeEvent.locationX, y: e.nativeEvent.locationY })} accessibilityRole="image"
      accessibilityLabel={`Preview of ${artboardTitle(name)}`} accessibilityHint="Tap a spot to comment on it">
      <Image source={{ uri: activePreview.uri }} style={{ width: drawnWidth, height: drawnHeight }} contentFit="contain"
        onLoad={e => {
            setPixels({ uri: activePreview.uri, width: e.source.width, height: e.source.height });
            rememberAspect(aspectScope, aspectBoard, e.source.height / e.source.width);
          }} />
    </Pressable>
    {pinOrder.map(group => {
      const c = group.comments[0];
      const grouped = group.comments.length > 1;
      return <Pin key={c.id} at={group.at} zoom={pinchZoom} number={grouped ? group.comments.length : c.number}
        selected={group.selected} label={pinGroupLabel(group.comments)} grouped={grouped}
        onPress={() => grouped ? setPinPicker({ key, id: c.id }) : selectFromPin(c)} kind={group.kind} />;
    })}
    {draftPin && <Pin at={draftPin} zoom={pinchZoom} number="+" kind="draft" selected />}
    </View>
  );
  const previewCard = activePreview ? (
    <Card onLayout={e => { previewTop.current = e.nativeEvent.layout.y; }}>
      <InnerCard style={styles.previewCard} onLayout={e => setMeasured(Math.round(e.nativeEvent.layout.width))}>
        {PINCH_ZOOM ? (
          <ScrollView key={key} ref={previewScroll} onScroll={trackPinch} onScrollEndDrag={trackPinch} scrollEventThrottle={16} maximumZoomScale={MAX_ZOOM} minimumZoomScale={1} pinchGestureEnabled bouncesZoom centerContent
            showsHorizontalScrollIndicator={false} showsVerticalScrollIndicator={false} style={{ height: viewportHeight }}>
            {previewContent}
          </ScrollView>
        ) : (
          <ScrollView ref={previewScroll} nestedScrollEnabled scrollEnabled={drawnHeight > viewportHeight} style={{ height: viewportHeight }}>
            <ScrollView ref={horizontalPreviewScroll} horizontal scrollEnabled={drawnWidth > shownWidth} style={{ height: drawnHeight }}>
              {previewContent}
            </ScrollView>
          </ScrollView>
        )}
      </InnerCard>
      {!PINCH_ZOOM && (
        <View style={styles.zoomBar}>
          <Button label={`Zoom ${stepZoom}×`} size="small" variant="raised" accessibilityLabel={`Zoom ${stepZoom}×`}
            accessibilityHint={`Changes the zoom to ${nextZoom(stepZoom)}×`} onPress={() => { haptic('selection'); setStepZoom(nextZoom); }} />
        </View>
      )}
    </Card>
  ) : preview.error ? (
    <Banner visible tone="info" title="No preview" body={preview.error} action={{ label: 'Retry', onPress: () => void preview.reload() }} />
  ) : boardError ? (
    <Banner visible tone="warning" title="Artboard unreadable" body={boardError} />
  ) : <Loading rows={5} />;

  const limit = commentLimit(text);
  const composer = draft && (
    <CardTitled title={`New comment at x ${draft.at.x}, y ${draft.at.y}`}>
      <TextInput value={text} onChangeText={setText} autoFocus multiline maxLength={MAX_COMMENT} placeholder="What should change here?"
        placeholderTextColor={colors.faint} accessibilityLabel="Comment" editable={busy !== 'new'}
        style={[type.body, styles.input, { color: colors.text, backgroundColor: colors.cardInner, borderColor: colors.borderInner }]} />
      {limit.hint && <Text accessibilityLiveRegion="polite" style={[type.footnote, styles.hint, { color: limit.over ? colors.danger : colors.muted }]}>{limit.hint}</Text>}
      <View style={styles.actions}>
        <Button label="Cancel" variant="plain" disabled={saving} onPress={cancel} />
        <Button label="Comment" variant="primary" loading={busy === 'new'} disabled={!text.trim() || limit.over} onPress={() => void submit()} />
      </View>
    </CardTitled>
  );

  const list = comments.value ? (
    thread.length || resolvedCount > 0 ? (
      <View ref={listRef} collapsable={false} onLayout={e => { listTop.current = e.nativeEvent.layout.y; }}>
      <CardTitled title="Comments" footer={comments.value.truncated ? <Text style={[type.footnote, { color: colors.muted }]}>Showing the newest comments.</Text> : undefined}>
        {resolvedCount > 0 && <Row title="Hide resolved" subtitle={`${resolvedCount} resolved`}
          trailing={<Toggle value={hideResolved} onValueChange={toggleResolved} accessibilityLabel="Hide resolved comments" />} />}
        {thread.map(c => (
          <View key={c.id} collapsable={false} ref={row => { if (row) rowRefs.current.set(c.id, row); else rowRefs.current.delete(c.id); }}>
          <CommentRow comment={c} subtitle={[size && !pinAt(c) ? OUTSIDE_PREVIEW : '', whereLabel(c), c.note].filter(Boolean).join(' · ')} selected={c.id === selected}
            pinned={c.status === 'open' && !!pinAt(c)}
            onPress={() => select(c)}
            status={canResolve ? { loading: busy === c.id, disabled: busy !== null, onPress: () => void toggle(c) } : undefined} />
          </View>
        ))}
      </CardTitled>
      </View>
    ) : <Text style={[type.footnote, styles.hint, { color: colors.muted }]}>{preview.value && canComment ? 'No comments yet. Tap the preview to add one.' : 'No comments yet.'}</Text>
  ) : comments.error ? <Failed title="Couldn’t load the comments" error={comments.error} retry={() => void comments.reload()} /> : null;

  return page(
    <>
      <Banner visible={!!error} tone="danger" title="Couldn’t save" body={error} />
      {previewCard}
      {composer}
      <AccessNote device={device} methods={['design.comment', 'design.resolve']} />
      {list}
      <Modal visible={!!pickedGroup} presentationStyle="pageSheet" animationType={reduceMotion ? 'none' : 'slide'} onRequestClose={closePinPicker}>
        <SafeAreaView style={[styles.pinPicker, { backgroundColor: colors.background }]} accessibilityViewIsModal onAccessibilityEscape={closePinPicker}>
          <ScrollView contentContainerStyle={styles.pinPickerContent}>
            <CardTitled title="Comments at this spot">
              {pickedGroup?.comments.map(c => (
                <Row key={c.id} title={`Comment ${c.number}`} subtitle={c.text} accessibilityLabel={commentLabel(c)}
                  onPress={() => { closePinPicker(); selectFromPin(c); }} />
              ))}
            </CardTitled>
            <Button label="Close" variant="raised" onPress={closePinPicker} />
          </ScrollView>
        </SafeAreaView>
      </Modal>
    </>,
  );
}

const styles = StyleSheet.create({
  previewCard: { overflow: 'hidden', padding: 0 },
  pin: { position: 'absolute', width: PIN_SIZE, height: PIN_SIZE, borderRadius: PIN_SIZE / 2, borderWidth: 2, alignItems: 'center', justifyContent: 'center' },
  pinText: { fontWeight: '700' },
  clusterPin: { borderRadius: geometry.chipRadius },
  pinPicker: { flex: 1 },
  pinPickerContent: { padding: geometry.screenMargin, gap: geometry.sectionGap },
  selectedPin: { borderWidth: SELECTED_PIN_BORDER, shadowOpacity: 0.45, shadowRadius: 6, shadowOffset: { width: 0, height: 0 } },
  input: { margin: geometry.cardPadding, minHeight: 72, paddingHorizontal: geometry.sectionGap, paddingVertical: geometry.sectionGap, borderRadius: geometry.innerRadius, borderCurve: 'continuous', borderWidth: geometry.hairline, textAlignVertical: 'top' },
  actions: { flexDirection: 'row', justifyContent: 'flex-end', gap: 8, padding: geometry.cardPadding },
  hint: { paddingHorizontal: geometry.rowInset },
  zoomBar: { flexDirection: 'row', justifyContent: 'flex-end', paddingTop: geometry.cardPadding },
});
