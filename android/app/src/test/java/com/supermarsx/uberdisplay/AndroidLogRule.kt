package com.supermarsx.uberdisplay

import android.util.Log
import org.junit.rules.TestRule
import org.junit.runner.Description
import org.junit.runners.model.Statement
import org.mockito.Mockito

/** Mock logging only; other accidental Android calls still fail plain JVM tests. */
class AndroidLogRule : TestRule {
    override fun apply(base: Statement, description: Description): Statement = object : Statement() {
        override fun evaluate() {
            Mockito.mockStatic(Log::class.java).use { base.evaluate() }
        }
    }
}
