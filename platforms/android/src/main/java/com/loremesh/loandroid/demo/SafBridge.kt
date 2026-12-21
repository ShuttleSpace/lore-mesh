package com.loremesh.loandroid.demo

object SafBridge {
    @Volatile var granted: Boolean = false
    @Volatile var uriString: String? = null
    @Volatile var finished: Boolean = false
}
