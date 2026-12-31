#ifndef PIXMAPADAPTER_H
#define PIXMAPADAPTER_H

#include <QColor>
#include <QImage>
#include <QPixmap>

#include <sircimage.hpp>
#include <tilegen.hpp>

class PixmapAdapter {

public:
  static tilegen::Picture pictureFromImage(const QImage &image);
  static QImage imageFromPicture(const tilegen::Picture &picture);
  static QColor colorFromSircColor(SircColor sircColor);
};

#endif // PIXMAPADAPTER_H
