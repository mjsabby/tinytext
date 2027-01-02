package io.github.mjsabby.tinytext

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.fonts.Font
import android.graphics.fonts.FontFamily
import android.graphics.fonts.FontStyle
import java.nio.ByteBuffer
import kotlin.math.ceil
import kotlin.math.max

/**
 * Draws letters for `tinytext-os`, which makes one of these for each backend and is the only one to call it. Put this file into your app.
 *
 * It takes Android 10 (API level 29), which is the first that takes fonts from memory. If your app is shrunk, this has to be kept:
 * `-keep class io.github.mjsabby.tinytext.TinyTextOs { *; }`
 */
class TinyTextOs(inter: ByteArray, interTnum: ByteArray, jetBrainsMono: ByteArray) {
    /** A picture that letters are drawn into one after the other. */
    private class Picture(private val config: Bitmap.Config) {
        var bitmap: Bitmap = Bitmap.createBitmap(128, 128, config)
            private set
        private val canvas = Canvas(bitmap)

        /** Nothing but so many pixels, all of them clear. */
        fun clear(width: Int, height: Int): Canvas {
            if (width * height * (if (config == Bitmap.Config.ALPHA_8) 1 else 4) <= bitmap.allocationByteCount) {
                // Otherwise all of it would be copied for each small letter once there was a large one.
                bitmap.reconfigure(width, height, config)
            } else {
                bitmap = Bitmap.createBitmap(width, height, config)
            }
            bitmap.eraseColor(0)
            canvas.setBitmap(bitmap)
            return canvas
        }
    }

    private val mask = Picture(Bitmap.Config.ALPHA_8)
    private val colors = Picture(Bitmap.Config.ARGB_8888)
    private val metrics = Paint.FontMetrics()
    private val drawn = IntArray(5)

    /** In the order of `FontFace`. */
    private val paints: List<Paint>

    /** The pixels of the letter that was drawn last: a byte for each, or red, green, blue and alpha, multiplied with alpha. */
    var pixels: ByteBuffer = ByteBuffer.allocateDirect(128 * 128 * 4)
        private set

    init {
        val (interFont, tnumFont, monoFont) = listOf(inter, interTnum, jetBrainsMono).map(::inMemory)
        val regular = family(interFont, 400)
        val semiBold = family(interFont, 600)
        paints = listOf(
            paint(typeface(400, "sans-serif", regular)),
            paint(typeface(400, "sans-serif", family(tnumFont, 400), regular)),
            paint(typeface(600, "sans-serif", semiBold)),
            paint(typeface(600, "sans-serif", family(tnumFont, 600), semiBold)),
            paint(typeface(400, "monospace", family(monoFont, 400))),
            paint(Typeface.DEFAULT, WHITE),
        )
        // A font with one weight takes this one without a word, and all that is bold would be drawn with it.
        val widths = listOf(paints[0], paints[2]).map { it.textSize = 2048f; it.measureText("H") }
        require(widths[0] != widths[1]) { "a font does not have the weights 400 and 600" }
    }

    /**
     * Draws a letter that begins `shift` pixels right of the pen, and leaves it in [pixels].
     *
     * Gives how many columns and rows there are, how many of them are left of the pen and above the baseline, and how many bytes it is from one
     * row to the next. Nothing if no font has the letter, or if it is too large.
     */
    fun draw(face: Int, text: String, size: Int, shift: Float): IntArray? {
        val paint = paints[face]
        paint.textSize = size.toFloat()
        // What belongs to the first character is not looked for, as a font may do without it.
        if (text.isEmpty() || !paint.hasGlyph(String(Character.toChars(text.codePointAt(0))))) return null

        // Nothing says for sure how far it reaches, so there is half of its size around it.
        val margin = (size + 1) / 2
        paint.getFontMetrics(metrics)
        val down = margin + ceil(-metrics.ascent).toInt()
        val width = 2 * margin + ceil(shift + paint.measureText(text)).toInt()
        val height = down + ceil(metrics.descent).toInt() + margin
        if (max(width, height) > LARGEST) return null

        val picture = if (face == EMOJI) colors else mask
        picture.clear(width, height).drawText(text, margin + shift, down.toFloat(), paint)
        val bitmap = picture.bitmap
        if (pixels.capacity() < bitmap.byteCount) pixels = ByteBuffer.allocateDirect(bitmap.byteCount)
        pixels.rewind()
        bitmap.copyPixelsToBuffer(pixels)

        drawn[0] = width
        drawn[1] = height
        drawn[2] = margin
        drawn[3] = down
        drawn[4] = bitmap.rowBytes
        return drawn
    }

    private companion object {
        const val EMOJI = 5
        const val LARGEST = 1022
        const val WHITE = 0xffffffff.toInt()

        /** White text is drawn fatter than it is, and black text thinner. Text of this colour is not, and of a mask only the shape is kept. */
        const val GRAY = 0xff808080.toInt()

        /** Fonts are only read from memory that does not move. */
        fun inMemory(font: ByteArray): ByteBuffer = ByteBuffer.allocateDirect(font.size).apply { put(font).rewind() }

        /** The font at a weight. It is said to have that weight, so that nothing is made bolder than it is. */
        fun family(font: ByteBuffer, weight: Int): FontFamily {
            val about = Font.Builder(font).setWeight(weight).setFontVariationSettings("'wght' $weight")
            return FontFamily.Builder(about.build()).build()
        }

        /** What the first family lacks comes from the others, and in the end from the system. */
        fun typeface(weight: Int, system: String, first: FontFamily, vararg others: FontFamily): Typeface {
            val builder = Typeface.CustomFallbackBuilder(first)
            others.forEach(builder::addCustomFallback)
            return builder.setStyle(FontStyle(weight, FontStyle.FONT_SLANT_UPRIGHT)).setSystemFallback(system).build()
        }

        fun paint(font: Typeface, of: Int = GRAY) = Paint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG).apply {
            typeface = font
            hinting = Paint.HINTING_OFF
            color = of
        }
    }
}
