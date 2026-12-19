package com.supermarsx.uberdisplay.protocol

object ProtocolDataTypes {
    const val STATE = 0
    const val CONFIGURE = 1
    const val STOP = 2
    const val FRAME = 3
    const val FRAME_DONE = 4
    const val POINTER_MOVE = 5
    const val POINTER_SHAPE = 6
    const val TAKE_SCREENSHOT = 7
    const val TOUCH = 8
    const val PEN = 9
    const val UNLOCK = 10
    const val SCALE = 11
    const val INPUT_CONFIG = 12
    const val INPUT_KEY = 13
    const val ERROR = 14
    const val KEYBOARD = 15
    const val COMMAND = 16
    const val CAPABILITIES = 17
    const val DEVICE_INFO = 18
    const val SET_NAME = 19
    const val PROFILE_OFFER = 20
    const val PROFILE_CHUNK = 21
    const val PROFILE_PUSH = 22
    const val PROFILE_ACK = 23
    const val PROFILE_REQUEST = 24
    const val DISPLAY_CAPS = 25

    /** Host -> device: the PC's id, name and app version. */
    const val HOST_INFO = 26

    /** Device -> host: relative pointer input from the Touchpad screen. */
    const val MOUSE_EVENT = 27

    /** Device -> host: a button the host defined was pressed, released or is held (id only). */
    const val HOST_ACTION = 28

    /** Host -> device: how a `HostAction` went, or (with an empty id) which page to show. */
    const val HOST_ACTION_RESULT = 29

    /** Device -> host: characters to type as they are (28 and 29 belong to host actions). */
    const val TEXT_INPUT = 30
}
