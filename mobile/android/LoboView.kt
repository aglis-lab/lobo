// Android View host driving `lobo::ffi` (`include/lobo.h`) via JNI.
// Handles WindowInsets (status bar, cutout, navigation bar, IME keyboard), multi-touch,
// InputConnection soft keyboard & IME composition, predictive Back, and ClipboardManager.

package dev.lobo.android

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Canvas
import android.text.InputType
import android.util.AttributeSet
import android.view.Choreographer
import android.view.MotionEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.nio.ByteBuffer

class LoboView @JvmOverloads constructor(
  context: Context,
  attrs: AttributeSet? = null,
) : View(context, attrs) {

  private var handle: Long = 0L
  private var bitmap: Bitmap? = null
  private var tickScheduled = false
  private var imeEnabled = false
  private var imeInputType = 0

  private val frameCallback = Choreographer.FrameCallback {
    tickScheduled = false
    tickNow()
  }

  init {
    isFocusable = true
    isFocusableInTouchMode = true
    val density = resources.displayMetrics.density.coerceAtLeast(0.25f)
    handle = nativeCreate(1f, 1f, density)
    syncDarkMode()

    ViewCompat.setOnApplyWindowInsetsListener(this) { _, insets ->
      val bars = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
      )
      val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
      val d = resources.displayMetrics.density.coerceAtLeast(0.25f)
      if (handle != 0L) {
        nativeSetSafeArea(handle, bars.left / d, bars.top / d, bars.right / d, bars.bottom / d)
        nativeSetViewInsets(handle, ime.left / d, ime.top / d, ime.right / d, ime.bottom / d)
        scheduleTick()
      }
      insets
    }
  }

  fun onHostPause() {
    if (handle != 0L) nativeSuspend(handle)
  }

  fun onHostResume() {
    if (handle != 0L) {
      nativeResume(handle)
      scheduleTick()
    }
  }

  /** Forward from `OnBackPressedCallback`. Returns `true` if Lobo consumed the back press. */
  fun handleBackPressed(): Boolean {
    if (handle == 0L) return false
    val consumed = nativeBack(handle)
    if (consumed) scheduleTick()
    return consumed
  }

  fun destroy() {
    Choreographer.getInstance().removeFrameCallback(frameCallback)
    if (handle != 0L) {
      nativeDestroy(handle)
      handle = 0L
    }
  }

  private fun scheduleTick() {
    if (!tickScheduled && handle != 0L) {
      tickScheduled = true
      Choreographer.getInstance().postFrameCallback(frameCallback)
    }
  }

  private fun tickNow() {
    val h = handle
    if (h == 0L) return
    val info = nativeTick(h)
    val hasFrame = info[0] != 0
    val requestNext = info[1] != 0
    val nextIme = info[2] != 0
    imeInputType = info[3]
    val pw = info[4]
    val ph = info[5]

    if (hasFrame && pw > 0 && ph > 0) {
      val pixels = nativeCopyPixels(h)
      if (pixels != null) {
        var bmp = bitmap
        if (bmp == null || bmp.width != pw || bmp.height != ph) {
          bmp = Bitmap.createBitmap(pw, ph, Bitmap.Config.ARGB_8888)
          bitmap = bmp
        }
        bmp.copyPixelsFromBuffer(ByteBuffer.wrap(pixels))
        invalidate()
      }
    }

    if (nextIme != imeEnabled) {
      imeEnabled = nextIme
      val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
      if (imeEnabled) {
        requestFocus()
        imm?.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
      } else {
        imm?.hideSoftInputFromWindow(windowToken, 0)
      }
    }
    if (requestNext) scheduleTick()
  }

  override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
    super.onSizeChanged(w, h, oldw, oldh)
    if (handle == 0L || w <= 0 || h <= 0) return
    val d = resources.displayMetrics.density.coerceAtLeast(0.25f)
    nativeResize(handle, w / d, h / d, d)
    scheduleTick()
  }

  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    syncDarkMode()
  }

  private fun syncDarkMode() {
    if (handle == 0L) return
    val night = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
      Configuration.UI_MODE_NIGHT_YES
    nativeSetDarkMode(handle, night)
    scheduleTick()
  }

  override fun onDraw(canvas: Canvas) {
    bitmap?.let { canvas.drawBitmap(it, 0f, 0f, null) }
  }

  override fun onTouchEvent(event: MotionEvent): Boolean {
    if (handle == 0L) return false
    val d = resources.displayMetrics.density.coerceAtLeast(0.25f)
    when (event.actionMasked) {
      MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
        val idx = event.actionIndex
        nativeTouch(handle, 0, event.getPointerId(idx).toLong(), event.getX(idx) / d, event.getY(idx) / d)
      }
      MotionEvent.ACTION_MOVE -> {
        for (i in 0 until event.pointerCount) {
          nativeTouch(handle, 1, event.getPointerId(i).toLong(), event.getX(i) / d, event.getY(i) / d)
        }
      }
      MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
        val idx = event.actionIndex
        nativeTouch(handle, 2, event.getPointerId(idx).toLong(), event.getX(idx) / d, event.getY(idx) / d)
      }
      MotionEvent.ACTION_CANCEL -> {
        for (i in 0 until event.pointerCount) {
          nativeTouch(handle, 3, event.getPointerId(i).toLong(), event.getX(i) / d, event.getY(i) / d)
        }
      }
    }
    scheduleTick()
    return true
  }

  override fun onCheckIsTextEditor(): Boolean = imeEnabled

  override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
    outAttrs.inputType = when (imeInputType) {
      1 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
      2 -> InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_FLAG_DECIMAL
      3 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
      4 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
      5 -> InputType.TYPE_CLASS_PHONE
      6 -> InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
      else -> InputType.TYPE_CLASS_TEXT
    }
    return object : BaseInputConnection(this, false) {
      override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean {
        if (handle != 0L) {
          nativeImePreedit(handle, text.toString())
          scheduleTick()
        }
        return true
      }

      override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
        if (handle != 0L) {
          syncClipboardFromAndroid()
          nativeImeCommit(handle, text.toString())
          scheduleTick()
        }
        return true
      }

      override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
        if (handle != 0L && beforeLength > 0) {
          repeat(beforeLength) { nativeKey(handle, 0x7F, 0) }
          scheduleTick()
        }
        return true
      }
    }
  }

  private fun syncClipboardFromAndroid() {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    val text = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()
    if (text != null) nativeSetClipboard(text)
  }

  fun pushClipboardToAndroid(text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    cm?.setPrimaryClip(ClipData.newPlainText("Lobo", text))
  }

  override fun getAccessibilityNodeProvider(): android.view.accessibility.AccessibilityNodeProvider {
    return object : android.view.accessibility.AccessibilityNodeProvider() {
      override fun createAccessibilityNodeInfo(
        virtualViewId: Int
      ): android.view.accessibility.AccessibilityNodeInfo {
        val info = android.view.accessibility.AccessibilityNodeInfo.obtain(this@LoboView, virtualViewId)
        info.packageName = context.packageName
        info.className = "android.view.View"
        if (handle != 0L) {
          info.contentDescription = nativeAccessibilityJson(handle)
        }
        return info
      }

      override fun performAction(virtualViewId: Int, action: Int, arguments: android.os.Bundle?): Boolean {
        if (handle == 0L) return false
        val kind = when (action) {
          android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK -> 0
          android.view.accessibility.AccessibilityNodeInfo.ACTION_ACCESSIBILITY_FOCUS -> 1
          else -> return super.performAction(virtualViewId, action, arguments)
        }
        val ok = nativeAccessibilityAction(handle, virtualViewId.toLong(), kind, "")
        if (ok) scheduleTick()
        return ok
      }
    }
  }

  private external fun nativeCreate(width: Float, height: Float, scale: Float): Long
  private external fun nativeDestroy(handle: Long)
  private external fun nativeResize(handle: Long, width: Float, height: Float, scale: Float)
  private external fun nativeSetSafeArea(handle: Long, l: Float, t: Float, r: Float, b: Float)
  private external fun nativeSetViewInsets(handle: Long, l: Float, t: Float, r: Float, b: Float)
  private external fun nativeSetDarkMode(handle: Long, dark: Boolean)
  private external fun nativeSuspend(handle: Long)
  private external fun nativeResume(handle: Long)
  private external fun nativeTouch(handle: Long, phase: Int, id: Long, x: Float, y: Float): Boolean
  private external fun nativeKey(handle: Long, codepoint: Int, modifiers: Int): Boolean
  private external fun nativeImePreedit(handle: Long, text: String): Boolean
  private external fun nativeImeCommit(handle: Long, text: String): Boolean
  private external fun nativeBack(handle: Long): Boolean
  private external fun nativeSetClipboard(text: String)
  private external fun nativeAccessibilityJson(handle: Long): String
  private external fun nativeAccessibilityAction(handle: Long, nodeId: Long, kind: Int, arg: String): Boolean
  private external fun nativeTick(handle: Long): IntArray
  private external fun nativeCopyPixels(handle: Long): ByteArray?
}
