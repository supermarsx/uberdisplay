package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.controller.ConnectionController
import org.junit.Assert.assertEquals
import org.junit.Test

class ConnectionControllerTest {
    @get:org.junit.Rule
    val androidLog = AndroidLogRule()

    @Test
    fun startTcpMovesToWaiting() {
        val controller = ConnectionController()
        controller.startTcp()
        assertEquals(ConnectionState.WAITING, controller.stateStore().state.value)
        controller.stop()
    }

    @Test
    fun markConnectedMovesToConnected() {
        val controller = ConnectionController()
        controller.startTcp()
        controller.markConnected()
        assertEquals(ConnectionState.CONNECTED, controller.stateStore().state.value)
        controller.stop()
    }

    @Test
    fun unsolicitedConnectionDoesNotStartSession() {
        val session = org.mockito.Mockito.mock(com.supermarsx.uberdisplay.session.SessionManager::class.java)
        val controller = ConnectionController(sessionManager = session)
        controller.markConnected()
        assertEquals(ConnectionState.IDLE, controller.stateStore().state.value)
        org.mockito.Mockito.verifyNoInteractions(session)
    }

    @Test
    fun stopMovesToIdle() {
        val controller = ConnectionController()
        controller.startTcp()
        controller.stop()
        assertEquals(ConnectionState.IDLE, controller.stateStore().state.value)
    }
}
