package com.zhongbai233.epub.reader.model

/** Bounded decoded bodies; the catalogue does not read chapter content. */
internal class LazyChapterList(
    override val size: Int,
    private val load: (Int) -> Chapter,
) : AbstractList<Chapter>() {
    private val decoding = Any()
    private val cache = object : LinkedHashMap<Int, Chapter>(8, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, Chapter>?): Boolean = size > 8
    }
    val residentCount: Int get() = synchronized(cache) { cache.size }
    // Rendering may request an evicted neighbor synchronously. Never cache a failed read.
    override fun get(index: Int): Chapter {
        if (index !in indices) throw IndexOutOfBoundsException()
        return try {
            checked(index)
        } catch (failure: Exception) {
            Chapter("Error", emptyList())
        }
    }

    fun checked(index: Int): Chapter {
        if (index !in 0 until size) throw IndexOutOfBoundsException()
        synchronized(cache) { cache[index]?.let { return it } }
        // Serialize expensive misses, but let a frame read an already cached chapter.
        synchronized(decoding) {
            synchronized(cache) { cache[index]?.let { return it } }
            val loaded = load(index)
            synchronized(cache) { cache[index] = loaded }
            return loaded
        }
    }
}

internal fun List<Chapter>.checkedChapter(index: Int): Chapter =
    if (this is LazyChapterList) checked(index) else get(index)
