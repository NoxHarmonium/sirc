#ifndef NOTIMPLEMENTED_HPP
#define NOTIMPLEMENTED_HPP

#include <stdexcept>
#include <string>

// Thrown for anything the tool cannot do yet, instead of writing wrong data
class NotImplementedError : public std::logic_error {
public:
  explicit NotImplementedError(const std::string &what)
      : std::logic_error("not implemented yet: " + what) {}
};

#endif // NOTIMPLEMENTED_HPP
