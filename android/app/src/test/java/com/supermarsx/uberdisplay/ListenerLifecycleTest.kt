package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.ListenerLifecycle
import com.supermarsx.uberdisplay.ui.ListenerLifecycle.Action
import com.supermarsx.uberdisplay.ui.ListenerLifecycle.Inputs
import com.supermarsx.uberdisplay.ui.ListenerLifecycle.StreamAction
import org.junit.Assert.assertEquals
import org.junit.Test

/** When the listener runs: in front always, in the background only for a reason. */
class ListenerLifecycleTest {
    private val home = Inputs(
        setupDone = true, foreground = true, linked = false, paused = false,
        keepListening = false, graceSec = 0
    )

    @Test
    fun listensWheneverTheAppIsInFront() {
        // Home, Settings, a session screen: all the same.
        assertEquals(Action.LISTEN, ListenerLifecycle.decide(home))
        assertEquals(Action.LISTEN, ListenerLifecycle.decide(home.copy(linked = true)))
        assertEquals(Action.LISTEN, ListenerLifecycle.decide(home.copy(keepListening = true, graceSec = 30)))
    }

    @Test
    fun nothingListensBeforeTheSetupGuideIsDone() {
        assertEquals(Action.KEEP, ListenerLifecycle.decide(home.copy(setupDone = false)))
        assertEquals(Action.KEEP, ListenerLifecycle.decide(home.copy(setupDone = false, keepListening = true)))
    }

    @Test
    fun aPauseOnTheSessionScreenWinsOverEverything() {
        assertEquals(Action.STOP, ListenerLifecycle.decide(home.copy(paused = true)))
        assertEquals(Action.STOP, ListenerLifecycle.decide(home.copy(paused = true, keepListening = true)))
    }

    @Test
    fun inTheBackgroundItStopsUnlessThereIsAReason() {
        val background = home.copy(foreground = false)
        assertEquals(Action.STOP, ListenerLifecycle.decide(background))
        // A session in progress is never cut; the question is asked again when it ends.
        assertEquals(Action.KEEP, ListenerLifecycle.decide(background.copy(linked = true)))
        assertEquals(Action.LISTEN, ListenerLifecycle.decide(background.copy(keepListening = true)))
        assertEquals(Action.STOP_AFTER_GRACE, ListenerLifecycle.decide(background.copy(graceSec = 30)))
        // "Keep listening" makes the grace period irrelevant.
        assertEquals(Action.LISTEN, ListenerLifecycle.decide(background.copy(keepListening = true, graceSec = 30)))
    }

    @Test
    fun afterTheSessionEndsInTheBackgroundTheListenerStops() {
        val ended = home.copy(foreground = false, linked = false)
        assertEquals(Action.STOP, ListenerLifecycle.decide(ended))
    }

    @Test
    fun streamingFromHomeOpensSecondScreenOrAsks() {
        assertEquals(StreamAction.OPEN_SCREEN, ListenerLifecycle.onStreamStart(true, true, false, true))
        assertEquals(StreamAction.ASK, ListenerLifecycle.onStreamStart(true, true, false, false))
        // Already showing it.
        assertEquals(StreamAction.NOTHING, ListenerLifecycle.onStreamStart(true, true, true, true))
        // A "no video" Configure.
        assertEquals(StreamAction.NOTHING, ListenerLifecycle.onStreamStart(false, true, false, true))
        // Android does not let a background app open a screen.
        assertEquals(StreamAction.NOTHING, ListenerLifecycle.onStreamStart(true, false, false, true))
    }
}
